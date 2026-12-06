//! Procedural map generation from a seed and a few sliders.
//!
//! Generation is part of the deterministic core: the same [`MapGenParams`] produce an identical
//! [`Map`] on every machine, so peers can exchange parameters instead of whole maps.

use crate::map::Map;

/// Inputs to [`generate`]. All percentages are shares of the whole map area.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MapGenParams {
    /// Width in tiles, `1..=Map::MAX_SIDE`.
    pub width: i32,
    /// Height in tiles, `1..=Map::MAX_SIDE`.
    pub height: i32,
    /// Seed for all randomness in generation. Independent of the world's simulation seed.
    pub seed: u64,
    /// Share of tiles that are [`Terrain::Rock`](crate::Terrain::Rock), in percent.
    pub rock_pct: u8,
    /// Share of tiles that are [`Terrain::Mountain`](crate::Terrain::Mountain), in percent.
    /// Mountains sit inside rock regions where the rock share allows, not in open sand.
    pub mountain_pct: u8,
    /// Share of tiles that are [`Terrain::Dunes`](crate::Terrain::Dunes), in percent.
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

/// Generates a map from integer value-noise fBm.
///
/// Guarantees:
/// - Deterministic: equal `params` give equal maps on every platform and build. Uses only
///   integer arithmetic and its own seeded randomness, never the world's [`Rng`](crate::Rng).
/// - Each terrain's share and the ore share land within one percentage point (or one tile on
///   tiny maps) of the requested value: thresholds come from the noise distribution, not from
///   fixed cut-offs.
/// - Every ore tile is [`Terrain::Sand`](crate::Terrain::Sand) or
///   [`Terrain::Dunes`](crate::Terrain::Dunes) with a non-zero amount; all other tiles have none.
///
/// # Panics
/// If `!params.is_valid()`.
#[must_use]
pub fn generate(params: &MapGenParams) -> Map {
    assert!(
        params.is_valid(),
        "invalid map generation parameters: {params:?}"
    );
    todo!("M1-05")
}
