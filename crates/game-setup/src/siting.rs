//! Siting the bases on a generated map: each player's yard and refinery where its own ore is a
//! short drive away and there is room to grow, rock grown around bases that lack it, and the
//! starting units around them. Also the ore and room measures the editor's checks use.

use std::cmp::Reverse;

use game_core::mapgen::ore;
use game_core::path::{self, Pathfinder};
use game_core::{
    Ai, AiConfig, BuildingId, BuildingKind, FxVec, Item, Map, PlaceError, PlayerId, Terrain,
    UnitKind, World,
};

use crate::{GROUP, Note, PLAYERS, START_BUILDING, START_CREDITS, START_REFINERY};

/// How far west (player 0) and east (player 1) of the map centre the bases are sought, in
/// tiles.
const BASE_OFFSET: i32 = 10;

/// The map of `world` without its buildings: the ground it was set up on.
pub(crate) fn world_map_bare(world: &World) -> Map {
    let mut map = world.map().clone();
    for y in 0..map.height() {
        for x in 0..map.width() {
            map.set_blocked(x, y, false);
        }
    }
    map
}

/// How far around a cramped yard's centre [`pave_cramped_bases`] turns sand into rock at most,
/// in tiles: as far as [`Ai::find_site`] looks for sites.
const PAVE_RADIUS: i32 = game_core::ai::SITE_RADIUS;

/// How near ore [`pave_cramped_bases`] leaves sand alone, in tiles (as the generator keeps rock
/// clear of ore), so ore fields keep their sandy rim and buildings stay off the harvesters' way.
const PAVE_ORE_GAP: i32 = 2;

/// `map` (the one `world` was set up on, before any building) with rock grown around every
/// yard of `world` that lacks room for a proper base ([`room`] under [`full_room`]): flat sand
/// and dunes without ore within [`PAVE_ORE_GAP`] tiles become rock in a circle about the yard's
/// centre, widened a tile at a time up to [`PAVE_RADIUS`] until the base has room. `None` if
/// every base already has room. Each paved base goes to `notes`.
pub(crate) fn pave_cramped_bases(
    world: &World,
    mut map: Map,
    seed: u64,
    notes: &mut Vec<Note>,
) -> Option<Map> {
    let yard_kind = world.rules().building_kind(START_BUILDING)?;
    let full = full_room(world, yard_kind);
    // The bases alone on `map`: the starting units stand around the yards and leave later.
    let bases = |map: &Map| {
        let mut bare = World::new(world.rules().clone(), map.clone(), seed);
        for b in world.buildings() {
            // Placed before on this ground, and rock stays rock.
            let _ = bare.spawn_building(b.owner, b.kind, b.origin);
        }
        bare
    };
    let mut paved = false;
    for yard in world.buildings().iter().filter(|b| b.kind == yard_kind) {
        let home = (
            yard.origin.0 + yard.size.0 / 2,
            yard.origin.1 + yard.size.1 / 2,
        );
        if room(&bases(&map), yard.owner, yard_kind, home) >= full {
            continue;
        }
        for radius in 1..=PAVE_RADIUS {
            pave(&mut map, home, radius);
            if room(&bases(&map), yard.owner, yard_kind, home) >= full {
                break;
            }
        }
        notes.push(Note::Paved {
            player: yard.owner,
            at: home,
        });
        paved = true;
    }
    paved.then_some(map)
}

/// Turns the flat sand and dunes of `map` within `radius` tiles of `centre`, and without ore
/// within [`PAVE_ORE_GAP`] tiles, into rock.
fn pave(map: &mut Map, centre: (i32, i32), radius: i32) {
    for y in centre.1 - radius..=centre.1 + radius {
        for x in centre.0 - radius..=centre.0 + radius {
            let sandy = map
                .get(x, y)
                .is_some_and(|t| matches!(t.terrain, Terrain::Sand | Terrain::Dunes));
            let near_ore = (-PAVE_ORE_GAP..=PAVE_ORE_GAP).any(|dy| {
                (-PAVE_ORE_GAP..=PAVE_ORE_GAP)
                    .any(|dx| map.get(x + dx, y + dy).is_some_and(|t| t.ore > 0))
            });
            if distance_sq((x, y), centre) <= radius * radius
                && sandy
                && map.slope(x, y) == Some(0)
                && !near_ore
            {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
    }
}

/// Gives every player a base on its own side of the map centre ([`place_base`]): a
/// construction yard near its side point but where ore is a short drive away, and a refinery
/// beside it toward that ore. Then starting credits and its group of units on the open tiles
/// nearest the yard from which they can drive to the refinery (or around the side point if
/// there is no base).
///
/// Players are set up in turn, each base placed knowing the ones before it. If that leaves a
/// player whose nearest ore field is nearer an enemy base than its own ([`without_own_ore`]),
/// the setup starts over with those players placed last, so they pick their sites knowing
/// where the enemy stands; the second setup is kept if every player then has ore of its own.
/// What is worth telling goes to `notes`.
pub(crate) fn set_up_players(world: &mut World, notes: &mut Vec<Note>) {
    let fresh = world.clone();
    let order: Vec<u8> = (0..PLAYERS).collect();
    let mut told = Vec::new();
    set_up_in_order(world, &order, &mut told);
    let short = without_own_ore(world);
    if short.is_empty() {
        notes.append(&mut told);
        return;
    }
    let (mut last, mut first): (Vec<u8>, Vec<u8>) = order
        .into_iter()
        .partition(|&p| short.contains(&PlayerId(p)));
    first.append(&mut last);
    let mut retry = fresh;
    let mut retold = Vec::new();
    set_up_in_order(&mut retry, &first, &mut retold);
    if without_own_ore(&retry).is_empty() {
        *world = retry;
        notes.append(&mut retold);
        notes.push(Note::Reordered(first));
    } else {
        notes.append(&mut told);
        notes.push(Note::NoOwnOre(short));
    }
}

/// [`set_up_players`] with the players in `order`.
fn set_up_in_order(world: &mut World, order: &[u8], notes: &mut Vec<Note>) {
    let (width, height) = (world.map().width(), world.map().height());
    let centre = (width / 2, height / 2);
    let yard = world.rules().building_kind(START_BUILDING);
    let refinery = world.rules().building_kind(START_REFINERY);
    for &player in order {
        let owner = PlayerId(player);
        let side = if player % 2 == 0 { -1 } else { 1 };
        let home = (centre.0 + side * BASE_OFFSET, centre.1);
        // At least HALF_MARGIN tiles into its own half of the map.
        let own_half = |x: i32| side * (x - centre.0) >= HALF_MARGIN;
        // Ore on its own side of the centre line (a column on it holds none).
        let own_ore = |x: i32, _| side * (2 * x + 1 - width) > 0;
        let base = yard
            .and_then(|kind| place_base(world, owner, kind, refinery, home, own_half, &own_ore));
        match base {
            Some(base) => {
                notes.push(Note::Yard {
                    player: owner,
                    at: base.centre,
                });
                if refinery.is_some() && base.refinery.is_none() {
                    notes.push(Note::NoRefinerySite(owner));
                }
            }
            None if yard.is_some() => notes.push(Note::NoYardSite(owner)),
            None => {}
        }
        world.set_credits(owner, START_CREDITS);
        // Units gather around the yard's centre, or the side point without one, where they
        // can drive to the base's last building (the refinery, or else the yard).
        let region = base.and_then(|base| {
            let last = world.building(base.last())?;
            home_region(world.map(), last.origin, last.size)
        });
        let gather = base.map_or(home, |base| base.centre);
        if !spawn_group(world, owner, gather, region) {
            notes.push(Note::NoUnitTile(owner));
        }
    }
}

/// How far from the map's centre line, into its own half, a yard's centre must lie (where the
/// map has such sites), so two bases drawn to the same ore never share a spot or wall each
/// other's harvesters in.
const HALF_MARGIN: i32 = 6;

/// The path cost of one straight step on sand ([`path`]): a base moved one tile further from
/// its side point must bring ore at least this much closer.
pub(crate) const STEP_COST: u32 = 4 * path::STRAIGHT_COST;

/// How many yard sites that count [`place_base`] compares, once one of them gives every base
/// ore of its own.
const BASE_TRIES: usize = 24;

/// How many yard sites [`place_base`] tries at most, looking for one that gives every base ore
/// of its own and room to grow, before it settles for the best of the rest (or the nearest).
/// Past the first [`BASE_TRIES`] that count, it tries only sites that [`OwnOreGuess`] expects
/// to give every base ore of its own.
const MAX_BASE_TRIES: usize = 240;

/// [`room`] counts up to this many of each building the yard makes: a proper base, room for
/// the AI's build order (no kind more than twice) and as much again for the player.
const ROOM_COPIES: usize = 4;

/// What [`place_base`] built.
#[derive(Clone, Copy, Debug)]
struct Base {
    /// The yard's centre tile.
    centre: (i32, i32),
    yard: BuildingId,
    /// `None` if the rules have no refinery, or no site was found for it.
    refinery: Option<BuildingId>,
}

impl Base {
    /// The building harvesters unload at and units gather by: the refinery, or else the yard.
    fn last(&self) -> BuildingId {
        self.refinery.unwrap_or(self.yard)
    }
}

/// How a trial base ranks in [`place_base`]: lower is better, field by field.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Rank {
    /// No room even for one of each building the yard makes.
    cramped: bool,
    /// Some base's nearest ore field is not its own ([`without_own_ore`]).
    short: bool,
    /// The room to build on ([`room`]), most first.
    room: Reverse<usize>,
    /// The drive to own ore from the refinery plus [`STEP_COST`] per tile from the nearest site.
    score: u32,
    /// The try it came from: earlier wins.
    attempt: usize,
}

/// Places `owner`'s yard (`kind`) and refinery (`refinery`, if the rules have one) near `home`
/// where its own ore is close by path.
///
/// Its own ore is the ore on tiles passing `own_ore` (all ore, if none does): ore on the
/// far side of the map, even when a short drive away, is the enemy's to take, and harvesters
/// sent there drive into its guns. Every valid yard site whose centre column passes `own_half`
/// (or every valid site, if none does) is scored by its drive to own ore ([`drive_to_ore`])
/// plus [`STEP_COST`] per tile it lies from the valid site nearest `home`. The best
/// [`BASE_TRIES`] are tried on a copy of the world, with the refinery beside the yard
/// ([`place_refinery`]); a trial counts if the refinery fits and every base still touches the
/// region richest in ore once both stand ([`reaches_ore`]), since buildings can wall in the
/// ground a site was scored from. The trials that count are ranked by [`Rank`]; [`pave_cramped_bases`]
/// makes room where no site has it.
///
/// Once [`BASE_TRIES`] trials have counted, the search turns strict: until a trial has both room
/// for one of each building and ore of its own for every base, it goes on, but only with sites
/// [`OwnOreGuess`] expects to give every base ore of its own and only counting trials that have
/// both, up to [`MAX_BASE_TRIES`] sites. With no trial that counts, or no ore in reach, the yard
/// (and, where it fits, the refinery) goes on the site nearest `home`.
fn place_base(
    world: &mut World,
    owner: PlayerId,
    kind: BuildingKind,
    refinery: Option<BuildingKind>,
    home: (i32, i32),
    own_half: impl Fn(i32) -> bool,
    own_ore: &dyn Fn(i32, i32) -> bool,
) -> Option<Base> {
    let (w, h) = footprint(world, kind)?;
    let centre_of = |(x, y): (i32, i32)| (x + w / 2, y + h / 2);
    // Valid but for nearness to a base, which a first building cannot have.
    let mut valid: Vec<(i32, i32)> = sites_by_distance(world, (w, h), home)
        .filter(|&site| {
            matches!(
                world.can_place(owner, kind, site),
                Ok(()) | Err(PlaceError::TooFar)
            )
        })
        .collect();
    if valid.iter().any(|&site| own_half(centre_of(site).0)) {
        valid.retain(|&site| own_half(centre_of(site).0));
    }
    let nearest = *valid.first()?;
    let away_cost = |site| {
        STEP_COST
            * distance_sq(centre_of(site), centre_of(nearest))
                .isqrt()
                .unsigned_abs()
    };
    let to_ore = to_ore(world.map(), own_ore);
    let mut scored: Vec<(u32, usize)> = valid
        .iter()
        .enumerate()
        .filter_map(|(rank, &site)| {
            let drive = drive_to_ore(world.map(), site, (w, h), &to_ore)?;
            Some((drive + away_cost(site), rank))
        })
        .collect();
    scored.sort_unstable();
    // The yard and, if the rules have one, the refinery, if both went up.
    let build = |world: &mut World, site| {
        let yard = world.spawn_building(owner, kind, site).ok()?;
        let refinery = match refinery {
            Some(refinery) => Some(place_refinery(world, owner, refinery, site, own_ore)?),
            None => None,
        };
        Some(Base {
            centre: centre_of(site),
            yard,
            refinery,
        })
    };
    // Room for one of each building: enough to grow (a proper base is more, see `room`).
    let some = full_room(world, kind) / ROOM_COPIES;
    let mut best: Option<(Rank, World, Base)> = None;
    let (mut counted, mut tries) = (0, 0);
    // Drives from every ore field, for a quick guess whether a site leaves every base ore of
    // its own, made only once the search turns strict.
    let mut guess: Option<OwnOreGuess> = None;
    for (attempt, &(_, rank)) in scored.iter().enumerate() {
        let strict = counted >= BASE_TRIES;
        let good_found = (best.as_ref()).is_some_and(|(rank, ..)| !rank.short && !rank.cramped);
        if (strict && good_found) || tries >= MAX_BASE_TRIES {
            break;
        }
        let site = valid[rank];
        if strict
            && !guess
                .get_or_insert_with(|| OwnOreGuess::new(world, owner))
                .own(world.map(), site, (w, h))
        {
            continue;
        }
        tries += 1;
        let mut trial = world.clone();
        let Some(base) = build(&mut trial, site) else {
            continue;
        };
        if !reaches_ore(&trial, owner) {
            continue;
        }
        let short = !without_own_ore(&trial).is_empty();
        let room = room(&trial, owner, kind, base.centre);
        if strict && (short || room < some) {
            continue;
        }
        counted += 1;
        // The drive from the base's last building: the refinery, where harvesters unload.
        let last = trial.building(base.last()).expect("just built");
        let Some(drive) = drive_to_ore(
            trial.map(),
            last.origin,
            last.size,
            &self::to_ore(trial.map(), own_ore),
        ) else {
            continue;
        };
        let rank = Rank {
            cramped: room < some,
            short,
            room: Reverse(room),
            score: drive + away_cost(site),
            attempt,
        };
        if best.as_ref().is_none_or(|(best, ..)| rank < *best) {
            best = Some((rank, trial, base));
        }
    }
    if let Some((_, trial, base)) = best {
        *world = trial;
        return Some(base);
    }
    // The yard on the nearest site, and the refinery beside it if it fits.
    let yard = world.spawn_building(owner, kind, nearest).ok()?;
    let refinery =
        refinery.and_then(|refinery| place_refinery(world, owner, refinery, nearest, own_ore));
    Some(Base {
        centre: centre_of(nearest),
        yard,
        refinery,
    })
}

/// How many buildings `owner`, with its yard (`yard`) centred on `home`, can put up where the AI
/// would ([`Ai::find_site`]) with a free tile all round each, on a copy of `world`: one of each
/// building the yard makes (walls aside, which go up side by side) in turn, round after round,
/// until one does not fit or [`ROOM_COPIES`] rounds are done. Some generated starts sit on a
/// rock patch with room for the yard and refinery but little else, where a base never grows.
pub(crate) fn room(world: &World, owner: PlayerId, yard: BuildingKind, home: (i32, i32)) -> usize {
    let mut trial = world.clone();
    let ai = Ai::new(owner, AiConfig::default());
    let kinds = room_kinds(&trial, yard);
    let rounds = core::iter::repeat_n(&kinds, ROOM_COPIES).flatten();
    rounds
        .take_while(|&&kind| {
            ai.find_site(&trial, kind, home).is_some_and(|site| {
                let size = footprint(&trial, kind).expect("a building type");
                let lane =
                    ring(trial.map(), site, size).all(|(x, y)| !trial.map().is_blocked(x, y));
                lane && trial.spawn_building(owner, kind, site).is_ok()
            })
        })
        .count()
}

/// The buildings [`room`] fits: those the yard (`yard`) makes, walls aside.
fn room_kinds(world: &World, yard: BuildingKind) -> Vec<BuildingKind> {
    let rules = world.rules();
    (rules.made_at(yard).into_iter())
        .filter_map(|item| match item {
            Item::Building(kind) => Some(kind),
            Item::Unit(_) => None,
        })
        .filter(|&kind| rules.building(kind).is_some_and(|t| !t.wall))
        .collect()
}

/// [`room`] for a base with room enough: [`ROOM_COPIES`] of each building.
pub(crate) fn full_room(world: &World, yard: BuildingKind) -> usize {
    ROOM_COPIES * room_kinds(world, yard).len()
}

/// Whether every player's last building, `owner`'s included, touches the walkable region that
/// holds the most ore (on a tie, the lowest-numbered one), so a new base neither walls itself
/// in nor an earlier one, not even with a little ore beside it.
fn reaches_ore(world: &World, owner: PlayerId) -> bool {
    let map = world.map();
    let pathfinder = Pathfinder::new(map);
    let mut ore = std::collections::BTreeMap::<u32, u32>::new();
    for y in 0..map.height() {
        for x in 0..map.width() {
            let amount = map.get(x, y).map_or(0, |t| u32::from(t.ore));
            if let (true, Some(region)) = (amount > 0, pathfinder.region(x, y)) {
                *ore.entry(region).or_default() += amount;
            }
        }
    }
    let Some(richest) = ore
        .iter()
        .max_by_key(|&(&region, &amount)| (amount, Reverse(region)))
        .map(|(&region, _)| region)
    else {
        return false;
    };
    let mut owners: Vec<PlayerId> = world.buildings().iter().map(|b| b.owner).collect();
    owners.sort_unstable();
    owners.dedup();
    owners.contains(&owner)
        && owners.into_iter().all(|player| {
            world
                .buildings()
                .iter()
                .rfind(|b| b.owner == player)
                .is_some_and(|b| {
                    ring(map, b.origin, b.size)
                        .any(|(x, y)| pathfinder.region(x, y) == Some(richest))
                })
        })
}

/// Places `owner`'s refinery where the rules allow, preferring the site with the shortest drive
/// to its own ore (on a tile passing `own_ore`, see [`to_ore`]; [`drive_to_ore`]), then the one nearest the yard at `yard_site`.
pub(crate) fn place_refinery(
    world: &mut World,
    owner: PlayerId,
    kind: BuildingKind,
    yard_site: (i32, i32),
    own_ore: &dyn Fn(i32, i32) -> bool,
) -> Option<BuildingId> {
    let size = footprint(world, kind)?;
    let candidates: Vec<(i32, i32)> = sites_by_distance(world, size, yard_site)
        .filter(|&site| world.can_place(owner, kind, site).is_ok())
        .collect();
    let to_ore = to_ore(world.map(), own_ore);
    let site = best_site(world.map(), size, &candidates, &to_ore, |_| 0)
        .or_else(|| candidates.first().copied())?;
    world.spawn_building(owner, kind, site).ok()
}

/// For every tile, the cost of the cheapest drive from it to ore on a tile passing `own`, or
/// to any ore if no ore tile does ([`ore::drive_costs`]).
fn to_ore(map: &Map, own: &dyn Fn(i32, i32) -> bool) -> Vec<u32> {
    let ore = |x, y| map.get(x, y).is_some_and(|t| t.ore > 0);
    let any_own = (0..map.height()).any(|y| (0..map.width()).any(|x| own(x, y) && ore(x, y)));
    ore::drive_costs(map, |x, y| ore(x, y) && (own(x, y) || !any_own))
}

/// The ore fields of `map`: its 8-connected groups of ore tiles, each as row-major tile
/// indices, in the order of their first tiles.
fn ore_fields(map: &Map) -> Vec<Vec<usize>> {
    let ore = |x, y| map.get(x, y).is_some_and(|t| t.ore > 0);
    let mut seen = vec![false; map.terrain_layer().len()];
    let mut fields = Vec::new();
    for y in 0..map.height() {
        for x in 0..map.width() {
            if !ore(x, y) || seen[tile_index(map, x, y)] {
                continue;
            }
            seen[tile_index(map, x, y)] = true;
            let mut field = vec![(x, y)];
            let mut next = 0;
            while let Some(&(fx, fy)) = field.get(next) {
                next += 1;
                for (dx, dy) in (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (dx, dy))) {
                    let (nx, ny) = (fx + dx, fy + dy);
                    if ore(nx, ny) && !seen[tile_index(map, nx, ny)] {
                        seen[tile_index(map, nx, ny)] = true;
                        field.push((nx, ny));
                    }
                }
            }
            fields.push(field.iter().map(|&(x, y)| tile_index(map, x, y)).collect());
        }
    }
    fields
}

/// For every player with a building, by player: the drive from its last building (the
/// refinery, where harvesters unload) to each ore field of [`ore_fields`] (`u32::MAX` if none
/// reaches it).
pub(crate) fn field_drives(world: &World) -> Vec<(PlayerId, Vec<u32>)> {
    let map = world.map();
    let fields = ore_fields(map);
    let mut owners: Vec<PlayerId> = world.buildings().iter().map(|b| b.owner).collect();
    owners.sort_unstable();
    owners.dedup();
    owners
        .into_iter()
        .map(|player| {
            let last = (world.buildings().iter())
                .rfind(|b| b.owner == player)
                .expect("an owner has a building");
            let ring: Vec<(i32, i32)> = ring(map, last.origin, last.size).collect();
            let costs = ore::drive_costs(map, |x, y| ring.contains(&(x, y)));
            let drives = (fields.iter())
                .map(|field| field.iter().map(|&i| costs[i]).min().unwrap_or(u32::MAX))
                .collect();
            (player, drives)
        })
        .collect()
}

/// A quick guess at whether a base placed at a site leaves every player with ore of its own
/// ([`without_own_ore`]), without building it: from every ore field's drive to every tile,
/// and with the site's yard footprint standing in for its refinery.
struct OwnOreGuess {
    /// Per ore field ([`ore_fields`]), the drive from it to every tile, row-major.
    from_field: Vec<Vec<u32>>,
    /// The other players' drives to every field, as [`field_drives`] gives them.
    others: Vec<(PlayerId, Vec<u32>)>,
    /// The player placing a base.
    owner: PlayerId,
}

impl OwnOreGuess {
    fn new(world: &World, owner: PlayerId) -> OwnOreGuess {
        let map = world.map();
        let mut field_of = vec![None; map.terrain_layer().len()];
        let fields = ore_fields(map);
        for (f, field) in fields.iter().enumerate() {
            for &i in field {
                field_of[i] = Some(f);
            }
        }
        let from_field = (0..fields.len())
            .map(|f| ore::drive_costs(map, |x, y| field_of[tile_index(map, x, y)] == Some(f)))
            .collect();
        let others = (field_drives(world).into_iter())
            .filter(|(player, _)| *player != owner)
            .collect();
        OwnOreGuess {
            from_field,
            others,
            owner,
        }
    }

    /// Whether a `size` base at `site` likely leaves every player ore of its own.
    fn own(&self, map: &Map, site: (i32, i32), size: (i32, i32)) -> bool {
        let ring: Vec<(i32, i32)> = ring(map, site, size).collect();
        let drives = (self.from_field.iter())
            .map(|costs| {
                (ring.iter())
                    .map(|&(x, y)| costs[tile_index(map, x, y)])
                    .min()
                    .unwrap_or(u32::MAX)
            })
            .collect();
        let mut all = self.others.clone();
        all.push((self.owner, drives));
        short_of_ore(&all).is_empty()
    }
}

/// The players with a building whose nearest ore field by path from their last building (see
/// [`field_drives`]) is not nearer that building than every other player's, or who reach no
/// ore: players without ore of their own, short of driving past an enemy base.
pub(crate) fn without_own_ore(world: &World) -> Vec<PlayerId> {
    short_of_ore(&field_drives(world))
}

/// Of players with their drives to every ore field (see [`field_drives`]), those whose nearest
/// field is not nearer them than every other player, or who reach no ore.
fn short_of_ore(drives: &[(PlayerId, Vec<u32>)]) -> Vec<PlayerId> {
    (drives.iter())
        .filter(|(player, own)| {
            let nearest = (0..own.len()).min_by_key(|&f| own[f]);
            !nearest.is_some_and(|f| {
                own[f] != u32::MAX
                    && (drives.iter())
                        .filter(|(other, _)| other != player)
                        .all(|(_, theirs)| own[f] < theirs[f])
            })
        })
        .map(|&(player, _)| player)
        .collect()
}

/// The cheapest drive to ore from a passable tile touching a `size` footprint at `site` (edge
/// or corner), from the costs `to_ore`; `None` if no such tile reaches ore.
fn drive_to_ore(map: &Map, (x, y): (i32, i32), (w, h): (i32, i32), to_ore: &[u32]) -> Option<u32> {
    ring(map, (x, y), (w, h))
        .map(|(rx, ry)| to_ore[tile_index(map, rx, ry)])
        .filter(|&cost| cost != u32::MAX)
        .min()
}

/// The on-map tiles touching a `(w, h)` footprint at `(x, y)` at an edge or corner, row by row.
fn ring(map: &Map, (x, y): (i32, i32), (w, h): (i32, i32)) -> impl Iterator<Item = (i32, i32)> {
    ((y - 1)..=(y + h))
        .flat_map(move |ry| ((x - 1)..=(x + w)).map(move |rx| (rx, ry)))
        .filter(move |&(rx, ry)| {
            map.in_bounds(rx, ry) && (!(x..x + w).contains(&rx) || !(y..y + h).contains(&ry))
        })
}

/// Of `candidates` (sites for a `size` footprint, best first on ties), the one with the lowest
/// drive to ore ([`drive_to_ore`]) plus `penalty(site)`. `None` if no ore is in reach of any.
fn best_site(
    map: &Map,
    size: (i32, i32),
    candidates: &[(i32, i32)],
    to_ore: &[u32],
    penalty: impl Fn((i32, i32)) -> u32,
) -> Option<(i32, i32)> {
    candidates
        .iter()
        .enumerate()
        .filter_map(|(rank, &site)| {
            let drive = drive_to_ore(map, site, size, to_ore)?;
            Some((drive.saturating_add(penalty(site)), rank))
        })
        .min()
        .map(|(_, rank)| candidates[rank])
}

/// The walkable region a building at `site` is reached from: that of the passable tile
/// touching it with the shortest drive to ore, or of the first passable one if none reaches
/// ore. `None` if nothing passable touches it.
pub(crate) fn home_region(map: &Map, site: (i32, i32), size: (i32, i32)) -> Option<u32> {
    let pathfinder = Pathfinder::new(map);
    let to_ore = to_ore(map, &|_, _| true);
    let passable: Vec<(i32, i32)> = ring(map, site, size)
        .filter(|&(x, y)| map.is_passable(x, y))
        .collect();
    let best = passable
        .iter()
        .min_by_key(|&&(x, y)| to_ore[tile_index(map, x, y)])?;
    pathfinder.region(best.0, best.1)
}

/// Row-major index of in-bounds tile `(x, y)`.
fn tile_index(map: &Map, x: i32, y: i32) -> usize {
    usize::try_from(y * map.width() + x).expect("on the map")
}

/// The footprint of `kind`.
pub(crate) fn footprint(world: &World, kind: BuildingKind) -> Option<(i32, i32)> {
    world.rules().building(kind).map(|t| (t.width, t.height))
}

/// Every origin where a `(w, h)` footprint fits on the map, its centre nearest `point`
/// first (ties in row order).
fn sites_by_distance(
    world: &World,
    (w, h): (i32, i32),
    point: (i32, i32),
) -> impl Iterator<Item = (i32, i32)> + use<> {
    let map = world.map();
    let mut sites: Vec<(i32, i32)> = (0..=map.height() - h)
        .flat_map(|y| (0..=map.width() - w).map(move |x| (x, y)))
        .collect();
    sites.sort_by_key(|&(x, y)| (distance_sq((x + w / 2, y + h / 2), point), y, x));
    sites.into_iter()
}

/// Spawns `owner`'s [`GROUP`] one unit per tile on the passable tiles nearest `gather`
/// (ties in row order), leaving a free ring around buildings; only in `region` (a walkable
/// region of [`Pathfinder::region`]) if given and it has room. `false` if no tile is walkable:
/// the group is left out.
pub(crate) fn spawn_group(
    world: &mut World,
    owner: PlayerId,
    gather: (i32, i32),
    region: Option<u32>,
) -> bool {
    let map = world.map();
    let pathfinder = Pathfinder::new(map);
    let in_region = |x: i32, y: i32| region.is_none_or(|r| pathfinder.region(x, y) == Some(r));
    let open = |x: i32, y: i32| {
        map.is_passable(x, y)
            && in_region(x, y)
            && (-1..=1).all(|dy| (-1..=1).all(|dx| !map.is_blocked(x + dx, y + dy)))
    };
    let mut tiles: Vec<(i32, i32)> = (0..map.height())
        .flat_map(|y| (0..map.width()).map(move |x| (x, y)))
        .filter(|&(x, y)| open(x, y))
        .collect();
    if tiles.is_empty() {
        // A cramped map: any passable tile will do.
        tiles = (0..map.height())
            .flat_map(|y| (0..map.width()).map(move |x| (x, y)))
            .filter(|&(x, y)| map.is_passable(x, y))
            .collect();
    }
    tiles.sort_by_key(|&tile| (distance_sq(tile, gather), tile.1, tile.0));
    if tiles.is_empty() {
        return false;
    }
    let kinds: Vec<UnitKind> = GROUP
        .iter()
        .filter_map(|name| world.rules().unit_kind(name))
        .collect();
    for (i, kind) in kinds.into_iter().enumerate() {
        // More units than tiles: they share the last ones (the sim spreads them out).
        let (x, y) = tiles[i.min(tiles.len() - 1)];
        world.spawn_unit(owner, kind, FxVec::tile_center(x, y));
    }
    true
}

pub(crate) fn distance_sq(a: (i32, i32), b: (i32, i32)) -> i32 {
    (a.0 - b.0).pow(2) + (a.1 - b.1).pow(2)
}
