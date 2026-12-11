//! Procedural map generation from a seed and a few sliders.
//!
//! Generation is part of the deterministic core: the same [`MapGenParams`] produce an identical
//! [`Map`] on every machine, so peers can exchange parameters instead of whole maps.
//!
//! # Algorithm
//! Every layer is a smooth noise field, and each terrain takes the best-scoring tiles of one
//! field, chosen by rank rather than by a fixed cut-off, so the requested shares hold for every
//! seed:
//!
//! 1. **Highlands** (rock and mountain together) are the highest tiles of an *elevation* field.
//! 2. **Mountains** are highland tiles, deepest first: tiles at least `MOUNTAIN_RIM` tiles from
//!    the lowland outrank all others, so mountains keep a rock rim wherever the plateaus have
//!    room. Among equally deep tiles, a *ridge* field that peaks along winding lines, plus
//!    elevation, decides, so mountains form ridges through the plateaus rather than filling them.
//!    Where ridges close a ring around room for a base, a pass is kept open through them (see
//!    `passes`).
//! 3. **Dunes** are the lowland tiles highest on a *dune* field whose lattice is stretched along
//!    a map diagonal, which draws elongated belts.
//! 4. **Heights**: solid highland becomes plateaus with cliff edges, mountains rise above them,
//!    and ramps join the walkable regions, with more on large plateaus. A plateau no ramp fits
//!    that has room for a base is sunk to the ground around it (see
//!    `elevation` for the rules).
//! 5. **Ore** lies on the lowland (sand and dune) tiles highest on a finer *ore* field, which
//!    makes compact fields. Tiles deep inside a field carry more ore than its rim. Where a base
//!    area would be more than a short drive from ore, the field is raised near it (see
//!    [`ore`]).
//!
//! Every field is fractal value noise (see `noise`), and each terrain takes its tiles by rank
//! (see `rank`), so equal scores never leave index-order patterns.

pub mod drives;
mod elevation;
mod grid;
mod noise;
pub mod ore;
mod passes;
mod rank;

use alloc::vec::Vec;

pub use crate::map::relief::{RAMP_WIDTH, Ramp};
pub use elevation::ElevationReport;

use crate::map::{Map, Terrain};
use grid::Grid;
use noise::{Fields, NOISE_MAX, mix64};
use rank::{cutoff, rank_key, score_of, select_top};

/// Inputs to [`generate`]. All percentages are shares of the whole map area.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MapGenParams {
    /// Width in tiles, `1..=Map::MAX_SIDE`.
    pub width: i32,
    /// Height in tiles, `1..=Map::MAX_SIDE`.
    pub height: i32,
    /// Seed for all randomness in generation. Independent of the world's simulation seed.
    pub seed: u64,
    /// Share of tiles that are [`Terrain::Rock`], in percent.
    pub rock_pct: u8,
    /// Share of tiles that are [`Terrain::Mountain`], in percent.
    /// Mountains sit inside rock regions where the rock share allows, not in open sand.
    pub mountain_pct: u8,
    /// Share of tiles that are [`Terrain::Dunes`], in percent.
    pub dunes_pct: u8,
    /// Share of tiles that carry ore, in percent. Ore lies only on sand and dunes, in clustered
    /// fields rather than scattered single tiles.
    pub ore_pct: u8,
}

impl MapGenParams {
    /// Whether [`generate`] accepts these parameters: both sides in `1..=Map::MAX_SIDE`,
    /// `rock + mountain + dunes <= 100` (sand fills the rest), and ore fits on the sand and
    /// dunes, i.e. `ore <= 100 - rock - mountain`.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        let side_ok = |side: i32| (1..=Map::MAX_SIDE).contains(&side);
        let [rock, mountain, dunes, ore] = [
            self.rock_pct,
            self.mountain_pct,
            self.dunes_pct,
            self.ore_pct,
        ]
        .map(u32::from);
        side_ok(self.width)
            && side_ok(self.height)
            && rock + mountain + dunes <= 100
            && ore + rock + mountain <= 100
    }
}

/// A 128×128 map with a balanced terrain mix.
impl Default for MapGenParams {
    fn default() -> MapGenParams {
        MapGenParams {
            width: 128,
            height: 128,
            seed: 0,
            rock_pct: 20,
            mountain_pct: 5,
            dunes_pct: 15,
            ore_pct: 8,
        }
    }
}

/// Ore on a tile at the rim of an ore field, in ore units.
///
/// Placeholder balance value: moves to the data files with M2-04.
const ORE_RIM_AMOUNT: u16 = 300;

/// Ore on a tile deep inside an ore field, in ore units. Amounts ramp linearly from
/// [`ORE_RIM_AMOUNT`] at a field's edge to this value [`ORE_RAMP`] noise units further in.
///
/// Placeholder balance value: moves to the data files with M2-04.
const ORE_CORE_AMOUNT: u16 = 900;

/// How far above the ore cut-off, in noise units out of `0..=NOISE_MAX`, a tile's ore-field value
/// must lie for it to carry [`ORE_CORE_AMOUNT`].
const ORE_RAMP: u32 = 4096;

/// Generates a map from integer value-noise fBm.
///
/// Guarantees:
/// - Deterministic: equal `params` give equal maps on every platform and build. Uses only
///   integer arithmetic and its own seeded randomness, never the world's [`Rng`](crate::Rng).
/// - Each terrain's share and the ore share land within one percentage point (or one tile on
///   tiny maps) of the requested value: thresholds come from the noise distribution, not from
///   fixed cut-offs.
/// - Every ore tile is [`Terrain::Sand`] or
///   [`Terrain::Dunes`] with a non-zero amount; all other tiles have none.
/// - Heights: lowland lies at level 0, solid highland at level 1 with a ring of cliff tiles,
///   mountains at level 2. Ramps join every walkable region to the largest one, except the
///   regions [`generate_with_report`] lists as closed.
/// - Bases: as far as the terrain mix allows, every base area ([`ore::base_areas`]) is open
///   (no closed region holds one) and lies within [`ore::MAX_ORE_DRIVE`] of ore. Mountain
///   passes, sunk plateaus and ore fields placed near bases see to it; tests check it for the
///   default mix and a range of others. A mix of mostly mountains, or with no ore, can defeat it.
///
/// # Panics
/// If `!params.is_valid()`.
#[must_use]
pub fn generate(params: &MapGenParams) -> Map {
    generate_with_report(params).0
}

/// [`generate`], also returning the ramps it placed and the walkable regions it could not join.
///
/// # Panics
/// If `!params.is_valid()`.
#[must_use]
pub fn generate_with_report(params: &MapGenParams) -> (Map, ElevationReport) {
    assert!(
        params.is_valid(),
        "invalid map generation parameters: {params:?}"
    );
    let grid = Grid {
        width: params.width.unsigned_abs(),
        height: params.height.unsigned_abs(),
    };
    let fields = Fields::new(params.seed, grid);
    let salt = fields.salt;
    let tiles = grid.len();

    // Counting the highlands from the combined share, then mountains within them, keeps rock
    // (the difference) within one tile of its own share.
    let highland_count = share(params.rock_pct + params.mountain_pct, tiles);
    let elevation = grid.sample(&fields.elevation);
    let highland = select_top(&elevation, |_| true, highland_count, salt);

    let mountain_score: Vec<u32> = grid
        .rim_distance(&highland)
        .into_iter()
        .zip(&elevation)
        .zip(grid.sample(&fields.ridge))
        .map(|((rim, &height), ridge)| mountain_score(rim, height, ridge))
        .collect();
    let mountain_count = share(params.mountain_pct, tiles);
    let mountain = passes::select_mountains(grid, &mountain_score, &highland, mountain_count, salt);

    // Rounding can make a lowland share one tile larger than the lowland itself.
    let lowland_count = tiles - highland_count;
    let dunes_count = share(params.dunes_pct, tiles).min(lowland_count);
    let dunes = select_top(
        &grid.sample(&fields.dunes),
        |i| !highland[i],
        dunes_count,
        salt,
    );

    let mut map = Map::new(params.width, params.height);
    for (i, (x, y)) in grid.coords().enumerate() {
        let terrain = match (highland[i], mountain[i], dunes[i]) {
            (true, true, _) => Terrain::Mountain,
            (true, false, _) => Terrain::Rock,
            (false, _, true) => Terrain::Dunes,
            (false, _, false) => Terrain::Sand,
        };
        map.set_terrain(x, y, terrain);
    }
    let report = elevation::elevate(&mut map, grid, &highland, fields.ramp_seed);

    let ore_count = share(params.ore_pct, tiles).min(lowland_count);
    let lowland: Vec<bool> = highland.iter().map(|&h| !h).collect();
    ore::place(
        &mut map,
        grid,
        &grid.sample(&fields.ore),
        &lowland,
        ore_count,
        salt,
    );
    (map, report)
}

/// The number of tiles that make up `pct` percent of `tiles`, rounded half up.
fn share(pct: u8, tiles: usize) -> usize {
    (usize::from(pct) * tiles + 50) / 100
}

/// A highland tile's claim to be a mountain, from its distance `rim` to the lowland (capped at
/// [`MOUNTAIN_RIM`]), its `elevation` and its `ridge` field value.
///
/// Distance dominates, so mountains keep [`MOUNTAIN_RIM`]` - 1` tiles of rock between them and
/// the lowland unless the plateaus are too thin to hold them all. Among tiles equally far in,
/// the ridge field's mid-level contour, which traces narrow winding lines, and high ground win.
fn mountain_score(rim: u8, elevation: u32, ridge: u32) -> u32 {
    let ridge_lift = NOISE_MAX - (2 * ridge).abs_diff(NOISE_MAX);
    // Lift and elevation are each at most NOISE_MAX, and so is their weighted mean: it stays in
    // the 16 bits below the rim distance.
    (u32::from(rim) << 16) | ((3 * ridge_lift + elevation) / 4)
}

/// Ore on a tile whose ore-field value lies `above` noise units over the field's cut-off.
fn ore_amount(above: u32) -> u16 {
    let span = u32::from(ORE_CORE_AMOUNT - ORE_RIM_AMOUNT);
    let amount = u32::from(ORE_RIM_AMOUNT) + span * above.min(ORE_RAMP) / ORE_RAMP;
    // At most ORE_CORE_AMOUNT, since `above` is capped at ORE_RAMP.
    u16::try_from(amount).unwrap_or(ORE_CORE_AMOUNT)
}

/// How far from the lowland (in tiles, counting diagonal steps as one) a highland tile must lie
/// to be preferred for mountains. Mountains then keep a rock rim of `MOUNTAIN_RIM - 1` tiles, so
/// units can pass around them and they never wall off sand directly.
const MOUNTAIN_RIM: u8 = 3;

#[cfg(test)]
mod tests;
