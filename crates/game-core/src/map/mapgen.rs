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
//! Each field is fractal value noise (fBm): octaves of hashed lattice values, interpolated with
//! smoothstep weights in 16.16 fixed point, each octave half the period and half the weight of
//! the previous one. Lattice values are a pure integer hash of (seed, layer, octave, lattice
//! point), so no generator state threads through the loops. Every octave's lattice is shifted by
//! its own seeded offset, so the lattice lines of different octaves never coincide; that hides
//! the axis-aligned grid plain value noise tends to show. Feature sizes scale with the map up to
//! a cap, so small maps hold a few plateaus and large maps more of them rather than bigger ones.
//!
//! # Ranking and ties
//! A tile's rank key holds its score in the high 32 bits and a seeded bijective scramble of its
//! index in the low 32 bits. Keys are therefore distinct, so exactly the requested number of
//! tiles clears a cut-off, and equal scores are ordered pseudo-randomly: no stripes or other
//! index-order patterns appear where a field is flat.

mod elevation;
pub mod ore;
mod passes;

use alloc::vec::Vec;

pub use crate::map::relief::{RAMP_WIDTH, Ramp};
pub use elevation::ElevationReport;

use crate::map::{Map, Terrain};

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

/// Which tiles are among the `count` eligible tiles with the highest `scores` (see [`cutoff`]).
fn select_top(
    scores: &[u32],
    eligible: impl Fn(usize) -> bool,
    count: usize,
    salt: u32,
) -> Vec<bool> {
    let cut = cutoff(scores, &eligible, count, salt);
    (0..scores.len())
        .map(|i| eligible(i) && cut.is_some_and(|cut| rank_key(scores[i], i, salt) >= cut))
        .collect()
}

/// The [`rank_key`] of the `count`-th best eligible tile, or `None` if `count` is zero. Because
/// keys are distinct, exactly `count` eligible tiles have a key at or above it.
///
/// Runs in expected linear time (quickselect). The result depends only on the set of keys, not
/// on the order the selection visits them, so it is deterministic.
///
/// # Panics
/// If fewer than `count` tiles are eligible: callers size `count` to the eligible tiles.
#[expect(
    clippy::panic,
    reason = "callers size `count` to the eligible tiles, so this only stops a generator bug"
)]
fn cutoff(
    scores: &[u32],
    eligible: impl Fn(usize) -> bool,
    count: usize,
    salt: u32,
) -> Option<u64> {
    if count == 0 {
        return None;
    }
    let mut keys: Vec<u64> = (0..scores.len())
        .filter(|&i| eligible(i))
        .map(|i| rank_key(scores[i], i, salt))
        .collect();
    let rest = keys
        .len()
        .checked_sub(count)
        .unwrap_or_else(|| panic!("cannot pick {count} of {} tiles", keys.len()));
    let (_, &mut key, _) = keys.select_nth_unstable(rest);
    Some(key)
}

/// The rank of tile `index` scoring `score`: the score decides, and equal scores fall back to a
/// bijective scramble of the index salted by `salt`, so distinct tiles have distinct keys.
#[expect(
    clippy::cast_possible_truncation,
    reason = "tile indices are below Map::MAX_SIDE^2 = 2^20"
)]
fn rank_key(score: u32, index: usize, salt: u32) -> u64 {
    (u64::from(score) << 32) | u64::from(scramble32(index as u32 ^ salt))
}

/// The score part of a [`rank_key`].
const fn score_of(key: u64) -> u32 {
    (key >> 32) as u32
}

/// A bijective 32-bit mix ("lowbias32", Chris Wellons): xor-shifts and odd multipliers are each
/// invertible, so distinct inputs give distinct outputs.
const fn scramble32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

/// A bijective 64-bit mix with full avalanche (the `SplitMix64` finaliser).
const fn mix64(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// The largest value of a noise field; the smallest is 0.
const NOISE_MAX: u32 = 0xffff;

/// Fractional bits of lattice positions and interpolation weights.
const FRAC_BITS: u32 = 16;

/// `1.0` in lattice-position fixed point.
const ONE: u64 = 1 << FRAC_BITS;

/// Fractional bits of an octave's per-half-tile step. Finer than [`FRAC_BITS`] so the rounding
/// of the step itself stays below one position unit across the whole map.
const STEP_BITS: u32 = 32;

/// How far from the lowland (in tiles, counting diagonal steps as one) a highland tile must lie
/// to be preferred for mountains. Mountains then keep a rock rim of `MOUNTAIN_RIM - 1` tiles, so
/// units can pass around them and they never wall off sand directly.
const MOUNTAIN_RIM: u8 = 3;

/// The finest octave period, in tiles. Finer octaves would add per-tile speckle, not shape.
const MIN_PERIOD: u32 = 3;

/// The most octaves a field may have. Octave weights are `2^(octaves - 1)` down to 1, so a
/// weighted sum of noise values stays below `2^MAX_OCTAVES * NOISE_MAX < 2^21`.
const MAX_OCTAVES: u32 = 5;

/// The map's tile grid, with sides already validated to `1..=Map::MAX_SIDE`.
#[derive(Clone, Copy)]
struct Grid {
    width: u32,
    height: u32,
}

impl Grid {
    /// The number of tiles.
    fn len(self) -> usize {
        // Both factors are at most 2^10, so this cannot overflow even a 32-bit usize.
        self.width as usize * self.height as usize
    }

    /// Every tile's coordinates in row-major order, matching the map's layer layout.
    fn coords(self) -> impl Iterator<Item = (i32, i32)> {
        let [width, height] = [self.width, self.height].map(u32::cast_signed);
        (0..height).flat_map(move |y| (0..width).map(move |x| (x, y)))
    }

    /// The period of the coarsest noise octave, in tiles: a quarter of the longer side, so a map
    /// holds a handful of large features, but no coarser than 40 tiles so large maps get more
    /// features rather than bigger ones.
    fn feature_period(self) -> u32 {
        (self.width.max(self.height) / 4).clamp(MIN_PERIOD, 40)
    }

    /// For every tile, its Chebyshev distance to the nearest tile outside `inside`, capped at
    /// [`MOUNTAIN_RIM`]: 0 outside, 1 next to the outside (diagonals included), and so on. Tiles
    /// beyond the map edge do not count as outside.
    ///
    /// A two-pass chamfer transform: the forward pass carries distances from the west and north,
    /// the backward pass from the east and south, which together cover all eight neighbours.
    fn rim_distance(self, inside: &[bool]) -> Vec<u8> {
        let (width, height) = (self.width as usize, self.height as usize);
        let mut distance: Vec<u8> = inside
            .iter()
            .map(|&inside| if inside { MOUNTAIN_RIM } else { 0 })
            .collect();
        // Lowers tile `i` to one more than its neighbour `j`. Distances never exceed
        // MOUNTAIN_RIM, so the `+ 1` cannot overflow.
        let relax = |distance: &mut [u8], i: usize, j: usize| {
            distance[i] = distance[i].min(distance[j] + 1);
        };
        for y in 0..height {
            for x in 0..width {
                let i = y * width + x;
                if x > 0 {
                    relax(&mut distance, i, i - 1);
                }
                if y > 0 {
                    let north = i - width;
                    relax(&mut distance, i, north);
                    if x > 0 {
                        relax(&mut distance, i, north - 1);
                    }
                    if x + 1 < width {
                        relax(&mut distance, i, north + 1);
                    }
                }
            }
        }
        for y in (0..height).rev() {
            for x in (0..width).rev() {
                let i = y * width + x;
                if x + 1 < width {
                    relax(&mut distance, i, i + 1);
                }
                if y + 1 < height {
                    let south = i + width;
                    relax(&mut distance, i, south);
                    if x + 1 < width {
                        relax(&mut distance, i, south + 1);
                    }
                    if x > 0 {
                        relax(&mut distance, i, south - 1);
                    }
                }
            }
        }
        distance
    }

    /// `mask` opened by one tile: a tile stays set if it lies in some fully set 3×3 block.
    /// Removes specks and strips under three tiles wide, keeps everything else. Tiles beyond
    /// the map edge count as set, so regions running off the map keep their edge tiles.
    fn open(self, mask: &[bool]) -> Vec<bool> {
        let (width, height) = (self.width.cast_signed(), self.height.cast_signed());
        let at = |m: &[bool], x: i32, y: i32| {
            #[expect(clippy::cast_sign_loss, reason = "checked to be on the map")]
            let inside =
                (x >= 0 && y >= 0 && x < width && y < height).then(|| m[(y * width + x) as usize]);
            inside.unwrap_or(true)
        };
        let block =
            |x: i32, y: i32| (-1..=1).flat_map(move |dy| (-1..=1).map(move |dx| (x + dx, y + dy)));
        let eroded: Vec<bool> = self
            .coords()
            .map(|(x, y)| block(x, y).all(|(nx, ny)| at(mask, nx, ny)))
            .collect();
        // Off-map tiles count as not eroded here: only real blocks spread.
        self.coords()
            .map(|(x, y)| {
                block(x, y).any(|(nx, ny)| {
                    nx >= 0 && ny >= 0 && nx < width && ny < height && at(&eroded, nx, ny)
                })
            })
            .collect()
    }

    /// The centre of tile `(x, y)` along the axes of a field lying in `orientation`, in half
    /// tiles so it stays an integer. Below `2^13` on every axis.
    fn half_position(self, orientation: Orientation, x: u32, y: u32) -> [u32; 2] {
        let (hx, hy) = (2 * x + 1, 2 * y + 1);
        match orientation {
            Orientation::Axes => [hx, hy],
            // Rotated by 45° and scaled by √2; adding 2 · height keeps the second axis
            // non-negative.
            Orientation::Diagonal => [hx + hy, hx + 2 * self.height - hy],
        }
    }

    /// The largest [`Grid::half_position`] on each axis.
    fn half_extent(self, orientation: Orientation) -> [u32; 2] {
        match orientation {
            Orientation::Axes => [2 * self.width - 1, 2 * self.height - 1],
            Orientation::Diagonal => [2 * (self.width + self.height - 1); 2],
        }
    }

    /// `field` at every tile centre, row-major.
    fn sample(self, field: &Fbm) -> Vec<u32> {
        let mut values = Vec::with_capacity(self.len());
        for y in 0..self.height {
            for x in 0..self.width {
                values.push(field.sample(self.half_position(field.orientation, x, y)));
            }
        }
        values
    }
}

/// The noise fields of one map, and the tie-break salt of its rankings.
struct Fields {
    elevation: Fbm,
    ridge: Fbm,
    dunes: Fbm,
    ore: Fbm,
    salt: u32,
    /// Orders the ramp sites.
    ramp_seed: u64,
}

impl Fields {
    /// Seeds every field of a map on `grid` from `seed`. Feature sizes follow
    /// [`Grid::feature_period`].
    fn new(seed: u64, grid: Grid) -> Fields {
        let period = grid.feature_period();
        let layer_seed = |layer: u64| mix64(seed ^ mix64(layer));
        let field = |layer: u64, period: [u32; 2], octaves: u32, orientation: Orientation| {
            let extent = grid.half_extent(orientation);
            Fbm::new(layer_seed(layer), period, octaves, orientation, extent)
        };
        Fields {
            elevation: field(1, [period; 2], 5, Orientation::Axes),
            ridge: field(2, [period / 2; 2], 2, Orientation::Axes),
            dunes: field(3, [period, period / 2], 3, Orientation::Diagonal),
            ore: field(4, [period / 2; 2], 2, Orientation::Axes),
            salt: (layer_seed(5) >> 32) as u32,
            ramp_seed: layer_seed(6),
        }
    }
}

/// How a field's lattice lies on the map.
#[derive(Clone, Copy)]
enum Orientation {
    /// Lattice axes follow the map axes.
    Axes,
    /// Lattice axes follow the map diagonals, so a stretched field does not line up with the
    /// map edges.
    Diagonal,
}

/// A fractal value-noise field: octaves of lattice noise, each with half the period and half the
/// weight of the one before. Values lie in `0..=NOISE_MAX`.
struct Fbm {
    orientation: Orientation,
    octaves: Vec<Octave>,
}

impl Fbm {
    /// A field seeded from `seed` whose first octave has lattice `period` (tiles, per axis), with
    /// up to `octaves` octaves, to be sampled at half-tile positions up to `extent`. Octaves
    /// finer than [`MIN_PERIOD`] are left out, but the first is always kept (with each period at
    /// least 1).
    ///
    /// # Panics
    /// If `octaves` is outside `1..=MAX_OCTAVES`.
    fn new(
        seed: u64,
        period: [u32; 2],
        octaves: u32,
        orientation: Orientation,
        extent: [u32; 2],
    ) -> Fbm {
        assert!(
            (1..=MAX_OCTAVES).contains(&octaves),
            "Fbm::new: {octaves} octaves"
        );
        let octaves = (0..octaves)
            .map(|o| (o, period.map(|p| (p >> o).max(1))))
            .take_while(|&(o, [pu, pv])| o == 0 || pu.min(pv) >= MIN_PERIOD)
            .map(|(o, period)| {
                let weight = 1 << (octaves - 1 - o);
                Octave::new(mix64(seed ^ mix64(u64::from(o))), period, weight, extent)
            })
            .collect();
        Fbm {
            orientation,
            octaves,
        }
    }

    /// The field at half-tile position `half` (along the field's own axes).
    fn sample(&self, half: [u32; 2]) -> u32 {
        // The weighted sum stays below 2^21 (see MAX_OCTAVES), and `total` is at least 1.
        let (sum, total) = self.octaves.iter().fold((0, 0), |(sum, total), octave| {
            (
                sum + octave.weight * octave.sample(half),
                total + octave.weight,
            )
        });
        sum / total
    }
}

/// One octave of an [`Fbm`]: hashed lattice values interpolated with smoothstep weights.
struct Octave {
    /// Lattice cells per half tile along each axis, in fixed point with [`STEP_BITS`]
    /// fractional bits: at most `2^(STEP_BITS - 1)`, for a period of one tile.
    step: [u64; 2],
    /// Lattice shift along each axis, 16.16 cells.
    offset: [u64; 2],
    weight: u32,
    /// The first lattice cell the octave's extent touches on each axis.
    origin: [u64; 2],
    /// Lattice points per row of `lattice`.
    columns: u64,
    /// The value of every lattice point from `origin` to one past the extent, row-major. Only a
    /// cache: each entry is the [`lattice_hash`] of its point, so hashing on demand would give
    /// the same field, just several times slower.
    lattice: Vec<u16>,
}

impl Octave {
    /// An octave with lattice `period` (tiles, per axis, at least 1) and fBm `weight`, seeded from
    /// `seed`, to be sampled at half-tile positions up to `extent`.
    fn new(seed: u64, period: [u32; 2], weight: u32, extent: [u32; 2]) -> Octave {
        let offset = mix64(!seed);
        let mut octave = Octave {
            // One half tile is `1 / (2 * period)` cells.
            step: period.map(|p| (1 << STEP_BITS) / (2 * u64::from(p))),
            // 16.16 offsets of up to 2^16 cells: octaves never share lattice lines, and lattice
            // coordinates stay below 2^17.
            offset: [offset & 0xffff_ffff, offset >> 32],
            weight,
            origin: [0; 2],
            columns: 0,
            lattice: Vec::new(),
        };
        // Positions grow with `half`, so half positions 0 and `extent` bound the cells sampled;
        // interpolation also reads the next point on each axis.
        let [first_u, first_v] = [0, 1].map(|axis| octave.position(axis, 0) >> FRAC_BITS);
        let [last_u, last_v] =
            [0, 1].map(|axis| (octave.position(axis, extent[axis]) >> FRAC_BITS) + 1);
        octave.origin = [first_u, first_v];
        octave.columns = last_u - first_u + 1;
        octave.lattice = (first_v..=last_v)
            .flat_map(|v| (first_u..=last_u).map(move |u| lattice_hash(seed, u, v)))
            .collect();
        octave
    }

    /// Half-tile coordinate `half` on `axis` as a 16.16 lattice position. `half` is below 2^13,
    /// so the product stays below 2^44.
    fn position(&self, axis: usize, half: u32) -> u64 {
        ((u64::from(half) * self.step[axis]) >> (STEP_BITS - FRAC_BITS)) + self.offset[axis]
    }

    /// The octave at half-tile position `half`, in `0..=NOISE_MAX`.
    fn sample(&self, half: [u32; 2]) -> u32 {
        let [(u, weight_u), (v, weight_v)] = [0, 1].map(|axis| {
            let position = self.position(axis, half[axis]);
            let cell = (position >> FRAC_BITS) - self.origin[axis];
            (cell, smoothstep(position & (ONE - 1)))
        });
        let corner = |index: u64| u64::from(self.lattice[lattice_index(index)]);
        let top_left = v * self.columns + u;
        let bottom_left = top_left + self.columns;
        let top = lerp(corner(top_left), corner(top_left + 1), weight_u);
        let bottom = lerp(corner(bottom_left), corner(bottom_left + 1), weight_u);
        narrow(lerp(top, bottom, weight_v))
    }
}

/// The value of lattice point `(u, v)` of the octave seeded with `seed`, in `0..=NOISE_MAX`.
/// Coordinates are below 2^32, so packing them into one word is injective.
const fn lattice_hash(seed: u64, u: u64, v: u64) -> u16 {
    (mix64(seed ^ (u << 32 | v)) >> 48) as u16
}

/// Converts an index into an octave's lattice table.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a lattice table has fewer points than the largest map has tiles, 2^20"
)]
const fn lattice_index(index: u64) -> usize {
    index as usize
}

/// Smoothstep `3t² − 2t³` of a 16.16 fraction `t` in `0..ONE`, as a 16.16 weight in `0..=ONE`.
/// The product is below `2^32 · 3 · 2^16 < 2^50`.
const fn smoothstep(t: u64) -> u64 {
    (t * t * (3 * ONE - 2 * t)) >> (2 * FRAC_BITS)
}

/// Blends `a` towards `b` by 16.16 weight `w` in `0..=ONE`. With `a` and `b` in
/// `0..=NOISE_MAX`, the result is too, and the sum below stays under 2^32.
const fn lerp(a: u64, b: u64, w: u64) -> u64 {
    (a * (ONE - w) + b * w) >> FRAC_BITS
}

/// Narrows a noise value (at most [`NOISE_MAX`]) to `u32`.
#[expect(
    clippy::cast_possible_truncation,
    reason = "noise values are at most NOISE_MAX"
)]
const fn narrow(value: u64) -> u32 {
    debug_assert!(value <= NOISE_MAX as u64, "noise value out of range");
    value as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rng;
    use alloc::string::String;
    use alloc::vec;

    /// Terrain mixes `(rock, mountain, dunes, ore)` covering the defaults, every extreme and
    /// awkward roundings.
    const MIXES: [(u8, u8, u8, u8); 15] = [
        (20, 5, 15, 8),
        (0, 0, 0, 0),
        (100, 0, 0, 0),
        (0, 100, 0, 0),
        (0, 0, 100, 0),
        (0, 0, 0, 100),
        (0, 0, 100, 100),
        (50, 50, 0, 0),
        (1, 99, 0, 0),
        (99, 1, 0, 0),
        (33, 33, 34, 34),
        (10, 40, 50, 50),
        (1, 1, 1, 1),
        (0, 7, 0, 93),
        (45, 5, 50, 50),
    ];

    fn params(width: i32, height: i32, seed: u64) -> MapGenParams {
        MapGenParams {
            width,
            height,
            seed,
            ..MapGenParams::default()
        }
    }

    fn with_mix(
        base: MapGenParams,
        (rock, mountain, dunes, ore): (u8, u8, u8, u8),
    ) -> MapGenParams {
        MapGenParams {
            rock_pct: rock,
            mountain_pct: mountain,
            dunes_pct: dunes,
            ore_pct: ore,
            ..base
        }
    }

    /// Tiles per terrain, indexed by discriminant, and the number of tiles with ore.
    fn census(map: &Map) -> ([usize; 4], usize) {
        let mut terrain = [0; 4];
        for &t in map.terrain_layer() {
            terrain[usize::from(t as u8)] += 1;
        }
        let ore = map.ore_layer().iter().filter(|&&ore| ore > 0).count();
        (terrain, ore)
    }

    /// Generates a map and checks every guarantee [`generate`] documents.
    fn generate_checked(params: &MapGenParams) -> Map {
        let (map, report) = generate_with_report(params);
        check_elevation(&map, &report, params);
        assert_eq!((map.width(), map.height()), (params.width, params.height));

        let tiles = map.terrain_layer().len();
        let ([sand, dunes, rock, mountain], ore) = census(&map);
        let sand_pct = 100 - params.rock_pct - params.mountain_pct - params.dunes_pct;
        for (what, count, pct) in [
            ("sand", sand, sand_pct),
            ("dunes", dunes, params.dunes_pct),
            ("rock", rock, params.rock_pct),
            ("mountain", mountain, params.mountain_pct),
            ("ore", ore, params.ore_pct),
        ] {
            // Rank selection does better than the documented "one percentage point, or one tile
            // on tiny maps": every share is within one tile, whatever the map size.
            let error = (100 * count).abs_diff(usize::from(pct) * tiles);
            assert!(
                error <= 100,
                "{what}: {count} of {tiles} tiles for {pct}% with {params:?}"
            );
        }

        for (&terrain, &ore) in map.terrain_layer().iter().zip(map.ore_layer()) {
            if ore > 0 {
                assert!(
                    matches!(terrain, Terrain::Sand | Terrain::Dunes),
                    "ore on {terrain:?} with {params:?}"
                );
                assert!((ORE_RIM_AMOUNT..=ORE_CORE_AMOUNT).contains(&ore), "{ore}");
            }
        }
        map
    }

    /// Checks the height guarantees [`generate`] documents.
    fn check_elevation(map: &Map, report: &ElevationReport, params: &MapGenParams) {
        let step = Map::STEPS_PER_LEVEL;
        // Levels: each flat tile sits at a level its terrain allows.
        for (x, y) in tiles_of(map) {
            let corners = map.tile_corners(x, y).expect("on the map");
            assert!(
                corners.iter().all(|&h| h <= 2 * step),
                "({x}, {y}) {params:?}"
            );
            if map.slope(x, y) == Some(0) {
                let levels: &[u8] = match terrain_at(map, x, y).expect("on the map") {
                    Terrain::Sand | Terrain::Dunes => &[0],
                    Terrain::Rock => &[0, 1],
                    // Specks too thin to raise stay low.
                    Terrain::Mountain => &[0, 1, 2],
                };
                assert!(
                    levels.contains(&(corners[0] / step)) && corners[0].is_multiple_of(step),
                    "({x}, {y}) at {} {params:?}",
                    corners[0]
                );
            }
        }

        // Ramps: straight wedges falling one step per tile between flat ground.
        for ramp in &report.ramps {
            let (dx, dy) = ramp.down;
            let tile =
                |u: i32, v: i32| (ramp.top.0 + u * dx - v * dy, ramp.top.1 + u * dy + v * dx);
            let top = ramp.level * step;
            let flat_at = |(x, y): (i32, i32), h: u8| {
                map.is_passable(x, y) && map.tile_corners(x, y) == Some([h; 4])
            };
            for v in 0..RAMP_WIDTH {
                assert!(flat_at(tile(-1, v), top), "{ramp:?} {params:?}");
                assert!(flat_at(tile(i32::from(step), v), top - step), "{ramp:?}");
                for u in 0..i32::from(step) {
                    let (x, y) = tile(u, v);
                    assert!(map.is_passable(x, y), "{ramp:?} lane {v} row {u}");
                    assert_eq!(map.slope(x, y), Some(1), "{ramp:?} lane {v} row {u}");
                    let uphill = top - u8::try_from(u).expect("short");
                    let corners = map.tile_corners(x, y).expect("on the map");
                    assert_eq!(corners.iter().filter(|&&h| h == uphill).count(), 2);
                    assert_eq!(corners.iter().filter(|&&h| h == uphill - 1).count(), 2);
                }
            }
        }

        // Regions: every walkable tile lies in one region, apart from the closed ones.
        let regions = walkable_regions(map);
        let main = regions.iter().map(|region| region.len()).max().unwrap_or(0);
        let mut open = 0;
        for region in &regions {
            let first = region
                .iter()
                .min_by_key(|&&(x, y)| (y, x))
                .expect("non-empty");
            if !report.closed.contains(first) {
                open += 1;
                assert_eq!(region.len(), main, "only the largest region is open");
            }
        }
        assert_eq!(open, usize::from(!regions.is_empty()), "{params:?}");
        assert_eq!(regions.len(), report.closed.len() + open, "{params:?}");
        assert!(report.closed.is_sorted_by_key(|&(x, y)| (y, x)));
    }

    /// The 4-connected regions of passable tiles, found by flood fill.
    fn walkable_regions(map: &Map) -> Vec<Vec<(i32, i32)>> {
        let width = map.width();
        let index = |x: i32, y: i32| usize::try_from(y * width + x).expect("on the map");
        let mut seen = vec![false; map.terrain_layer().len()];
        let mut regions = Vec::new();
        for (x, y) in tiles_of(map) {
            if seen[index(x, y)] || !map.is_passable(x, y) {
                continue;
            }
            seen[index(x, y)] = true;
            let mut region = vec![(x, y)];
            let mut next = 0;
            while let Some(&(x, y)) = region.get(next) {
                next += 1;
                for (nx, ny) in [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)] {
                    if map.is_passable(nx, ny) && !seen[index(nx, ny)] {
                        seen[index(nx, ny)] = true;
                        region.push((nx, ny));
                    }
                }
            }
            regions.push(region);
        }
        regions
    }

    /// 64-bit FNV-1a over the map's size and all three layers.
    fn fingerprint(map: &Map) -> u64 {
        let size = [map.width(), map.height()].map(i32::to_le_bytes);
        let terrain = map.terrain_layer().iter().map(|&t| t as u8);
        let ore = map.ore_layer().iter().flat_map(|ore| ore.to_le_bytes());
        size.into_iter()
            .flatten()
            .chain(terrain)
            .chain(ore)
            .chain(map.height_layer().iter().copied())
            .fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
            })
    }

    /// The terrain at `(x, y)`, or `None` off the map.
    fn terrain_at(map: &Map, x: i32, y: i32) -> Option<Terrain> {
        map.get(x, y).map(|tile| tile.terrain)
    }

    /// Every tile's coordinates, row-major.
    fn tiles_of(map: &Map) -> impl Iterator<Item = (i32, i32)> {
        let width = map.width();
        (0..map.height()).flat_map(move |y| (0..width).map(move |x| (x, y)))
    }

    /// The map as text: `.` sand, `~` dunes, `#` rock, `^` mountain, `o` ore on sand, `O` ore on
    /// dunes. One line per row.
    fn ascii(map: &Map) -> String {
        let mut text = String::new();
        for (x, y) in tiles_of(map) {
            let tile = map.get(x, y).expect("tiles_of yields tiles of the map");
            text.push(match (tile.terrain, tile.ore > 0) {
                (Terrain::Sand, false) => '.',
                (Terrain::Sand, true) => 'o',
                (Terrain::Dunes, false) => '~',
                (Terrain::Dunes, true) => 'O',
                (Terrain::Rock, _) => '#',
                (Terrain::Mountain, _) => '^',
            });
            if x + 1 == map.width() {
                text.push('\n');
            }
        }
        text
    }

    #[test]
    fn mixes_are_valid() {
        for mix in MIXES {
            assert!(with_mix(params(8, 8, 0), mix).is_valid(), "{mix:?}");
        }
    }

    #[test]
    fn same_params_give_equal_maps() {
        for (width, height) in [(1, 1), (5, 3), (64, 64), (96, 48), (31, 200)] {
            for seed in [0, 1, u64::MAX] {
                let params = params(width, height, seed);
                assert_eq!(generate(&params), generate(&params), "{params:?}");
            }
        }
    }

    #[test]
    fn different_seeds_give_different_maps() {
        // Both layers must change with the seed, not just one of them.
        let maps: Vec<Map> = (0..32)
            .chain([u64::MAX, 1 << 63])
            .map(|seed| generate(&params(64, 64, seed)))
            .collect();
        for (i, a) in maps.iter().enumerate() {
            for b in &maps[i + 1..] {
                assert_ne!(a.terrain_layer(), b.terrain_layer());
                assert_ne!(a.ore_layer(), b.ore_layer());
            }
        }
    }

    #[test]
    fn shares_hold_across_sizes_and_mixes() {
        let sizes = [
            (1, 1),
            (1, 7),
            (7, 1),
            (2, 3),
            (10, 10),
            (37, 113),
            (64, 64),
            (96, 48),
            (128, 128),
            (Map::MAX_SIDE, 1),
            (1, Map::MAX_SIDE),
            (3, Map::MAX_SIDE),
        ];
        for (width, height) in sizes {
            for mix in MIXES {
                for seed in [0, 7, u64::MAX] {
                    generate_checked(&with_mix(params(width, height, seed), mix));
                }
            }
        }
    }

    #[test]
    fn shares_hold_on_every_tiny_map() {
        for width in 1..=6 {
            for height in 1..=6 {
                for mix in MIXES {
                    for seed in 0..4 {
                        generate_checked(&with_mix(params(width, height, seed), mix));
                    }
                }
            }
        }
    }

    #[test]
    fn shares_hold_for_random_valid_params() {
        let mut rng = Rng::new(0x6d61_7067_656e);
        for _ in 0..300 {
            let mut pct = |most: u8| u8::try_from(rng.range(0, i32::from(most) + 1)).unwrap();
            let rock = pct(100);
            let mountain = pct(100 - rock);
            let dunes = pct(100 - rock - mountain);
            let ore = pct(100 - rock - mountain);
            let params = MapGenParams {
                width: rng.range(1, 160),
                height: rng.range(1, 160),
                seed: u64::from(rng.next_u32()) << 32 | u64::from(rng.next_u32()),
                rock_pct: rock,
                mountain_pct: mountain,
                dunes_pct: dunes,
                ore_pct: ore,
            };
            generate_checked(&params);
        }
    }

    #[test]
    fn largest_map_meets_the_contract() {
        generate_checked(&params(Map::MAX_SIDE, Map::MAX_SIDE, 3));
    }

    #[test]
    fn mountains_keep_a_rock_rim() {
        // With the default mix the plateaus have room for every mountain away from their edges,
        // so no mountain may come within MOUNTAIN_RIM - 1 tiles of sand or dunes.
        let reach = i32::from(MOUNTAIN_RIM) - 1;
        for (width, height) in [(64, 64), (96, 48), (128, 128), (256, 256)] {
            for seed in 0..8 {
                let map = generate(&params(width, height, seed));
                let mountains = tiles_of(&map)
                    .filter(|&(x, y)| terrain_at(&map, x, y) == Some(Terrain::Mountain));
                for (x, y) in mountains {
                    for dy in -reach..=reach {
                        for dx in -reach..=reach {
                            assert!(
                                !matches!(
                                    terrain_at(&map, x + dx, y + dy),
                                    Some(Terrain::Sand | Terrain::Dunes)
                                ),
                                "lowland near mountain ({x}, {y}), {width}x{height} seed {seed}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn terrain_forms_coherent_regions() {
        // Salt-and-pepper terrain would put a boundary between most neighbouring tiles (about
        // two thirds for this mix); coherent regions put one between few of them.
        for (width, height) in [(96, 48), (128, 128), (256, 256)] {
            for seed in 0..8 {
                let map = generate(&params(width, height, seed));
                let (mut pairs, mut boundaries) = (0, 0);
                for (x, y) in tiles_of(&map) {
                    for (nx, ny) in [(x + 1, y), (x, y + 1)] {
                        if let Some(next) = terrain_at(&map, nx, ny) {
                            pairs += 1;
                            boundaries += usize::from(terrain_at(&map, x, y) != Some(next));
                        }
                    }
                }
                assert!(
                    boundaries * 100 < pairs * 15,
                    "{boundaries} of {pairs} neighbour pairs differ, {width}x{height} seed {seed}"
                );
            }
        }
    }

    /// The sizes of the 4-connected ore fields of `map`.
    fn ore_field_sizes(map: &Map) -> Vec<usize> {
        let index = |x: i32, y: i32| usize::try_from(y * map.width() + x).unwrap();
        let has_ore = |x: i32, y: i32| map.get(x, y).is_some_and(|tile| tile.ore > 0);
        let mut seen = vec![false; map.ore_layer().len()];
        let mut sizes = Vec::new();
        for (x, y) in tiles_of(map) {
            if !has_ore(x, y) || seen[index(x, y)] {
                continue;
            }
            seen[index(x, y)] = true;
            let mut stack = vec![(x, y)];
            let mut size = 0;
            while let Some((x, y)) = stack.pop() {
                size += 1;
                for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
                    if has_ore(nx, ny) && !seen[index(nx, ny)] {
                        seen[index(nx, ny)] = true;
                        stack.push((nx, ny));
                    }
                }
            }
            sizes.push(size);
        }
        sizes
    }

    #[test]
    fn ore_lies_in_fields() {
        for (width, height) in [(96, 48), (128, 128), (256, 256)] {
            for seed in 0..8 {
                let sizes = ore_field_sizes(&generate(&params(width, height, seed)));
                let total: usize = sizes.iter().sum();
                let in_specks: usize = sizes.iter().filter(|&&size| size < 4).sum();
                assert!(
                    in_specks * 100 <= total * 5,
                    "{in_specks} of {total} ore tiles in specks, {width}x{height} seed {seed}"
                );
            }
        }
    }

    #[test]
    fn ore_is_richer_inside_fields() {
        let map = generate(&params(128, 128, 5));
        let ore_at = |x: i32, y: i32| map.get(x, y).map_or(0, |tile| u32::from(tile.ore));
        // (sum, count) of amounts on tiles enclosed by ore and on tiles at a field's edge.
        let (mut inner, mut edge) = ((0, 0), (0, 0));
        for (x, y) in tiles_of(&map).filter(|&(x, y)| ore_at(x, y) > 0) {
            let enclosed = [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]
                .into_iter()
                .all(|(nx, ny)| ore_at(nx, ny) > 0);
            let bucket = if enclosed { &mut inner } else { &mut edge };
            *bucket = (bucket.0 + ore_at(x, y), bucket.1 + 1);
        }
        assert!(inner.1 > 0 && edge.1 > 0);
        // Mean inner amount above mean edge amount, compared without division.
        assert!(inner.0 * edge.1 > edge.0 * inner.1, "{inner:?} vs {edge:?}");
        assert!(map.ore_layer().contains(&ORE_CORE_AMOUNT));
    }

    #[test]
    fn ore_amount_ramps_from_rim_to_core() {
        assert_eq!(ore_amount(0), ORE_RIM_AMOUNT);
        assert_eq!(
            ore_amount(ORE_RAMP / 2),
            ORE_RIM_AMOUNT.midpoint(ORE_CORE_AMOUNT)
        );
        assert_eq!(ore_amount(ORE_RAMP), ORE_CORE_AMOUNT);
        assert_eq!(ore_amount(u32::MAX), ORE_CORE_AMOUNT);
        for above in 0..ORE_RAMP {
            assert!(ore_amount(above) <= ore_amount(above + 1));
        }
    }

    #[test]
    fn share_rounds_half_up() {
        assert_eq!(share(0, 1000), 0);
        assert_eq!(share(100, 1000), 1000);
        assert_eq!(share(100, 1), 1);
        assert_eq!(share(50, 3), 2);
        assert_eq!(share(1, 49), 0);
        assert_eq!(share(1, 50), 1);
        let largest = Grid {
            width: Map::MAX_SIDE.unsigned_abs(),
            height: Map::MAX_SIDE.unsigned_abs(),
        }
        .len();
        assert_eq!(share(100, largest), largest);
    }

    #[test]
    fn rank_keys_are_distinct_and_ordered_by_score() {
        let tiles = Grid {
            width: Map::MAX_SIDE.unsigned_abs(),
            height: Map::MAX_SIDE.unsigned_abs(),
        }
        .len();
        let mut keys: Vec<u64> = (0..tiles).map(|i| rank_key(7, i, 0x1234)).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), tiles);
        // Any higher score outranks every tie-break.
        assert!(keys.iter().all(|&key| rank_key(8, 0, 0x1234) > key));
        assert!(rank_key(1, 0, u32::MAX) > rank_key(0, tiles - 1, 0));
        assert_eq!(score_of(rank_key(NOISE_MAX, 99, 5)), NOISE_MAX);
    }

    #[test]
    fn ties_are_broken_without_index_patterns() {
        // All-equal scores on a 64x64 grid: half the tiles are picked, spread over every row and
        // column instead of forming a block or stripes in index order.
        let side = 64;
        let scores = vec![NOISE_MAX / 2; side * side];
        for salt in [0, 1, 0xdead_beef] {
            let picked = select_top(&scores, |_| true, side * side / 2, salt);
            assert_eq!(picked.iter().filter(|&&p| p).count(), side * side / 2);
            for line in 0..side {
                let row = (0..side).filter(|&x| picked[line * side + x]).count();
                let column = (0..side).filter(|&y| picked[y * side + line]).count();
                for count in [row, column] {
                    assert!((16..=48).contains(&count), "salt {salt}: line {line}");
                }
            }
        }
    }

    #[test]
    fn select_top_edge_cases() {
        let scores = [5, 1, 9, 9, 3];
        assert_eq!(select_top(&scores, |_| true, 0, 0), [false; 5]);
        assert_eq!(select_top(&scores, |_| true, 5, 0), [true; 5]);
        assert_eq!(
            select_top(&scores, |_| true, 2, 0),
            [false, false, true, true, false]
        );
        // Ineligible tiles are never picked, however well they score.
        assert_eq!(
            select_top(&scores, |i| i != 2, 2, 0),
            [true, false, false, true, false]
        );
        assert_eq!(
            select_top(&scores, |i| i % 2 == 1, 2, 0),
            [false, true, false, true, false]
        );
        assert!(select_top(&[], |_| true, 0, 0).is_empty());
    }

    #[test]
    #[should_panic(expected = "cannot pick 3 of 2 tiles")]
    fn select_top_panics_when_too_few_are_eligible() {
        let _ = select_top(&[1, 2, 3], |i| i > 0, 3, 0);
    }

    #[test]
    fn rim_distance_matches_brute_force() {
        let mut rng = Rng::new(99);
        for (width, height) in [(1, 1), (1, 9), (9, 1), (7, 5), (16, 16)] {
            let grid = Grid { width, height };
            let coords = || (0..height).flat_map(move |y| (0..width).map(move |x| (x, y)));
            for density in [0, 50, 80, 95, 100] {
                let inside: Vec<bool> = coords().map(|_| rng.range(0, 100) < density).collect();
                let distance = grid.rim_distance(&inside);
                for (i, (x, y)) in coords().enumerate() {
                    // Chebyshev distance to the nearest outside tile by exhaustive search,
                    // capped like rim_distance.
                    let nearest = coords()
                        .zip(&inside)
                        .filter(|&(_, &inside)| !inside)
                        .map(|((ox, oy), _)| ox.abs_diff(x).max(oy.abs_diff(y)))
                        .min()
                        .map_or(MOUNTAIN_RIM, |d| {
                            u8::try_from(d.min(u32::from(MOUNTAIN_RIM))).unwrap()
                        });
                    assert_eq!(distance[i], nearest, "({x}, {y}) in {width}x{height}");
                }
            }
        }
    }

    #[test]
    fn smoothstep_and_lerp_stay_in_range() {
        assert_eq!(smoothstep(0), 0);
        assert_eq!(smoothstep(ONE / 2), ONE / 2);
        let mut previous = 0;
        for t in 0..ONE {
            let s = smoothstep(t);
            assert!(previous <= s && s <= ONE, "smoothstep({t}) = {s}");
            previous = s;
        }
        let max = u64::from(NOISE_MAX);
        for w in [0, 1, ONE / 3, ONE / 2, ONE - 1, ONE] {
            assert_eq!(lerp(max, max, w), max);
            assert_eq!(lerp(0, 0, w), 0);
            assert!(lerp(0, max, w) <= max);
        }
        assert_eq!(lerp(100, 300, 0), 100);
        assert_eq!(lerp(100, 300, ONE), 300);
        assert_eq!(lerp(100, 300, ONE / 2), 200);
    }

    #[test]
    fn noise_is_smooth_and_spans_its_range() {
        // One octave of period P changes by at most 1.5 · NOISE_MAX / P per tile: smoothstep's
        // steepest slope is 1.5 lattice values per cell. Allow 2 for fixed-point rounding.
        let period = 16;
        let limit = 3 * NOISE_MAX / (2 * period) + 2;
        let grid = Grid {
            width: 200,
            height: 120,
        };
        let width = 200;
        for seed in 0..4 {
            let extent = grid.half_extent(Orientation::Axes);
            let values = grid.sample(&Fbm::new(seed, [period; 2], 1, Orientation::Axes, extent));
            assert!(values.iter().all(|&v| v <= NOISE_MAX));
            assert!(values.iter().any(|&v| v < NOISE_MAX / 4));
            assert!(values.iter().any(|&v| v > NOISE_MAX / 4 * 3));
            for (i, &value) in values.iter().enumerate() {
                let east = (i % width + 1 < width).then(|| i + 1);
                let south = values.get(i + width).map(|_| i + width);
                for j in [east, south].into_iter().flatten() {
                    assert!(value.abs_diff(values[j]) <= limit, "seed {seed}, tile {i}");
                }
            }
        }
    }

    #[test]
    #[should_panic(expected = "invalid map generation parameters")]
    fn panics_on_zero_width() {
        let _ = generate(&params(0, 10, 0));
    }

    #[test]
    #[should_panic(expected = "invalid map generation parameters")]
    fn panics_on_oversized_height() {
        let _ = generate(&params(10, Map::MAX_SIDE + 1, 0));
    }

    #[test]
    #[should_panic(expected = "invalid map generation parameters")]
    fn panics_on_terrain_over_100_percent() {
        let _ = generate(&with_mix(params(10, 10, 0), (50, 30, 21, 0)));
    }

    #[test]
    #[should_panic(expected = "invalid map generation parameters")]
    fn panics_on_ore_without_room() {
        let _ = generate(&with_mix(params(10, 10, 0), (50, 30, 0, 21)));
    }

    // Frozen fingerprints of generated maps. Peers share maps as parameters, so a change here
    // means every seed now produces a different map: shared seeds, saved games and replays from
    // before the change no longer reproduce. Only update the values for a deliberate algorithm
    // change.
    #[test]
    fn generated_maps_match_frozen_fingerprints() {
        let mixed = with_mix(params(77, 31, 0xdead_beef), (12, 6, 30, 20));
        for (params, expected) in [
            (MapGenParams::default(), 7_767_313_569_867_585_795),
            (mixed, 6_726_694_778_382_111_589),
        ] {
            assert_eq!(fingerprint(&generate(&params)), expected, "{params:?}");
        }
    }

    /// Checks that every base area of `map` reaches ore within [`ore::MAX_ORE_DRIVE`] and that
    /// no region `report` lists as closed holds one.
    fn check_ore_reach(map: &Map, report: &ElevationReport, params: &MapGenParams) {
        let to_ore = ore::drive_costs(map, |x, y| map.get(x, y).is_some_and(|t| t.ore > 0));
        let closed: Vec<(i32, i32)> = walkable_regions(map)
            .into_iter()
            .filter(|region| region.iter().any(|tile| report.closed.contains(tile)))
            .flatten()
            .collect();
        for area in ore::base_areas(map) {
            let at = i32::try_from(area[0]).expect("maps have at most 2^20 tiles");
            let first = (at % map.width(), at / map.width());
            let drive = area.iter().map(|&i| to_ore[i]).min().expect("non-empty");
            assert!(
                drive <= ore::MAX_ORE_DRIVE * ore::SAND_STEP,
                "area at {first:?}: {drive} {params:?}"
            );
            assert!(
                !closed.contains(&first),
                "area at {first:?} closed {params:?}"
            );
        }
    }

    #[test]
    fn every_base_area_has_ore_within_a_short_drive() {
        for seed in 0..32 {
            let params = params(128, 128, seed);
            let (map, report) = generate_with_report(&params);
            check_ore_reach(&map, &report, &params);
        }
        // Other sizes, and mixes from sparse ore to rough country.
        let mixes = [
            (20, 5, 15, 1),
            (30, 15, 10, 5),
            (45, 5, 50, 50),
            (33, 33, 34, 34),
        ];
        for (width, height) in [(128, 128), (96, 48), (256, 256)] {
            for mix in mixes {
                for seed in 0..2 {
                    let params = with_mix(params(width, height, seed), mix);
                    let (map, report) = generate_with_report(&params);
                    check_ore_reach(&map, &report, &params);
                }
            }
        }
    }

    #[test]
    fn plateaus_have_cliffs_and_ramps() {
        for seed in 0..8 {
            let params = params(128, 128, seed);
            let (map, report) = generate_with_report(&params);
            let regions = walkable_regions(&map);
            let walkable: usize = regions.iter().map(Vec::len).sum();
            let mut cliffs = 0;
            let mut plateau = 0;
            for (x, y) in tiles_of(&map) {
                let corners = map.tile_corners(x, y).expect("on the map");
                if map.slope(x, y) > Some(Map::MAX_WALK_SLOPE) {
                    cliffs += 1;
                }
                if map.is_buildable(x, y) && corners[0] == Map::STEPS_PER_LEVEL {
                    plateau += 1;
                }
            }
            // Raised rock: most of it is flat plateau top, with a cliff ring around.
            assert!(plateau > 1500, "{plateau} {params:?}");
            assert!((500..2000).contains(&cliffs), "{cliffs} {params:?}");
            assert!(report.ramps.len() >= 3, "{report:?}");
            // Closed regions are scraps, or ground walled in by mountains and the map edge:
            // together a few percent of the walkable ground at most.
            let closed: usize = regions
                .iter()
                .filter(|region| region.iter().any(|tile| report.closed.contains(tile)))
                .map(Vec::len)
                .sum();
            assert!(
                closed * 100 < 3 * walkable,
                "{closed} of {walkable} {params:?}"
            );
        }
    }

    #[test]
    fn open_removes_specks_and_thin_strips() {
        let grid = Grid {
            width: 8,
            height: 5,
        };
        let rows = [
            "#.....##", //
            "...###.#", //
            "##.###..", //
            "...###.#", //
            ".......#",
        ];
        let mask: Vec<bool> = rows
            .iter()
            .flat_map(|row| row.bytes().map(|b| b == b'#'))
            .collect();
        let opened: Vec<String> = grid
            .open(&mask)
            .chunks(8)
            .map(|row| row.iter().map(|&set| if set { '#' } else { '.' }).collect())
            .collect();
        // The 3×3 block survives; the speck, the 2-wide strip and the 1-wide column at the
        // east edge go, although tiles beyond the edge count as set.
        assert_eq!(
            opened,
            ["........", "...###..", "...###..", "...###..", "........"]
        );

        // A full map stays full: off-map tiles count as set while eroding.
        let full = Grid {
            width: 2,
            height: 2,
        };
        assert_eq!(full.open(&[true; 4]), [true; 4]);
    }

    #[test]
    fn heights_follow_the_seed() {
        let a = generate(&params(64, 64, 7));
        let b = generate(&params(64, 64, 8));
        assert_ne!(a.height_layer(), b.height_layer());
        assert_eq!(
            a.height_layer(),
            generate(&params(64, 64, 7)).height_layer()
        );
    }

    /// Prints a few maps for eyeballing:
    /// `cargo test -p game-core --release print_sample_maps -- --ignored --nocapture`.
    #[test]
    #[ignore = "prints maps for visual inspection"]
    fn print_sample_maps() {
        extern crate std;
        for seed in 0..4 {
            let params = params(96, 48, seed);
            std::println!("{params:?}\n{}", ascii(&generate(&params)));
        }
    }

    /// Prints generation times:
    /// `cargo test -p game-core --release print_generation_times -- --ignored --nocapture`.
    #[test]
    #[ignore = "prints timings; only meaningful in release builds"]
    fn print_generation_times() {
        extern crate std;
        const RUNS: u32 = 10;
        for side in [64, 128, 256, Map::MAX_SIDE] {
            let start = std::time::Instant::now();
            for seed in 0..RUNS {
                let _ = generate(&params(side, side, u64::from(seed)));
            }
            std::println!("{side}x{side}: {:?} per map", start.elapsed() / RUNS);
        }
    }
}
