//! Checks that the scenario is worth its checksum: the script holds every kind of command,
//! and running it exercises every rule (movement, harvesting, production, power, combat,
//! wrecks, threats, vision), so a determinism bug in any of them shows in the trace.

use std::collections::BTreeMap;

use game_core::{
    BaseLevel, BuildingId, Command, Event, Fx, FxVec, Job, Map, Order, PlayerId, Sight, Standing,
    Threat, Unit, UnitId, World, WreckId,
};

use crate::rules::{TURRET, WALL};
use crate::scenario::{PLAYERS, Scenario, TICKS};

#[test]
fn the_script_holds_every_kind_of_command() {
    let (world, log) = Scenario::base().build();
    let map = world.map();
    let commands = || log.iter().flatten();
    let moves = || {
        commands().filter_map(|c| match c {
            Command::Order {
                player,
                units,
                order: Order::Move(target),
                ..
            } => Some((*player, units, target.tile())),
            _ => None,
        })
    };
    let ignored = moves()
        .filter(|&(_, _, (tx, ty))| !map.is_passable(tx, ty))
        .count();
    let off_map = moves()
        .filter(|&(_, _, (tx, ty))| !map.in_bounds(tx, ty))
        .count();
    let unknown_ids = moves()
        .flat_map(|(_, units, _)| units)
        .filter(|id| world.unit(**id).is_none())
        .count();
    let foreign_ids = moves()
        .flat_map(|(player, units, _)| units.iter().map(move |id| (player, id)))
        .filter(|&(player, id)| world.unit(*id).is_some_and(|u| u.owner != player))
        .count();
    let placements = commands()
        .filter(|c| matches!(c, Command::PlaceBuilding { .. }))
        .count();
    let busy_ticks = log.iter().filter(|commands| commands.len() > 1).count();
    let count = |f: fn(&Command) -> bool| commands().filter(|c| f(c)).count();
    let queues = count(|c| matches!(c, Command::Queue { .. }));
    let cancels = count(|c| matches!(c, Command::Cancel { .. }));
    let rallies = count(|c| matches!(c, Command::SetRally { .. }));

    assert!(commands().count() > 400, "{}", commands().count());
    assert!(off_map > 10, "{off_map}");
    assert!(
        ignored > off_map + 10,
        "{ignored} ignored, {off_map} off the map"
    );
    assert!(unknown_ids > 10, "{unknown_ids}");
    assert!(foreign_ids > 100, "{foreign_ids}");
    assert!(placements > 100, "{placements}");
    assert!(queues > 100, "{queues}");
    assert!(cancels > 20, "{cancels}");
    assert!(rallies > 20, "{rallies}");
    assert!(busy_ticks > 100, "{busy_ticks}");
    for player in 0..PLAYERS {
        let units = world.units().iter().filter(|u| u.owner.0 == player);
        assert!(units.count() > 10, "player {player}");
    }
}

#[test]
fn the_script_exercises_the_rules() {
    let (mut world, log) = Scenario::base().build();
    let ore_at_start = ore(&world);
    for player in 0..PLAYERS {
        assert!(world.power(PlayerId(player)).is_short(), "starts short");
    }
    let mut tally = Tally::default();
    for commands in &log {
        let before = Before::take(&world, commands);
        world.step(commands);
        tally.power(&world, &before);
        tally.combat(&world, &before);
        tally.losses(&world, &before);
        tally.threats(&world, &before);
        tally.production(&world, &before);
        tally.harvesting(&world, &before, commands);
        tally.queues(&world, &before);
        tally.movement(&world, &before);
        tally.storms(&world, &before);
    }
    tally.check_movement(&world);
    tally.check_harvesting(&world, ore_at_start);
    tally.check_combat(&world);
    tally.check_production();
    tally.check_storms();
}

/// The ore left on the map.
fn ore(world: &World) -> u64 {
    world.map().ore_layer().iter().map(|&o| u64::from(o)).sum()
}

/// The world as it was before a tick, for comparing with after.
struct Before {
    short: Vec<bool>,
    units: Vec<Unit>,
    buildings: Vec<(BuildingId, u32)>,
    projectiles: Vec<u32>,
    wrecks: Vec<WreckId>,
    /// Placements the tick's commands try.
    tried: usize,
    spent: BTreeMap<BuildingId, u32>,
    credits: Vec<u32>,
    levels: Vec<BaseLevel>,
}

impl Before {
    fn take(world: &World, commands: &[Command]) -> Before {
        Before {
            short: (0..PLAYERS)
                .map(|p| world.power(PlayerId(p)).is_short())
                .collect(),
            units: world.units().to_vec(),
            buildings: world.buildings().iter().map(|b| (b.id, b.health)).collect(),
            projectiles: world.projectiles().iter().map(|p| p.id.0).collect(),
            wrecks: world.wrecks().iter().map(|w| w.id).collect(),
            tried: commands
                .iter()
                .filter(|c| matches!(c, Command::PlaceBuilding { .. }))
                .count(),
            spent: world
                .buildings()
                .iter()
                .map(|b| (b.id, b.production.spent))
                .collect(),
            credits: (0..PLAYERS).map(|p| world.credits(PlayerId(p))).collect(),
            levels: (0..PLAYERS)
                .map(|p| world.base_level(PlayerId(p)))
                .collect(),
        }
    }

    /// `unit` as it was, if it existed.
    fn was(&self, unit: &Unit) -> Option<&Unit> {
        self.units
            .binary_search_by_key(&unit.id, |u| u.id)
            .ok()
            .map(|i| &self.units[i])
    }

    /// The units that existed before, each paired with what it was.
    fn kept<'w>(&'w self, world: &'w World) -> impl Iterator<Item = (&'w Unit, &'w Unit)> {
        world.units().iter().filter_map(|u| Some((self.was(u)?, u)))
    }

    /// Whether building `id` is new this tick.
    fn is_new_building(&self, id: BuildingId) -> bool {
        self.buildings.binary_search_by_key(&id, |x| x.0).is_err()
    }
}

/// How often each rule took effect over the run.
#[derive(Default)]
struct Tally {
    moving_ticks: usize,
    arrived: usize,
    short: usize,
    climbs: usize,
    detours: usize,
    carried_over: usize,
    path_nodes: u32,
    /// The height each unit was at when it last got a new target.
    order_height: BTreeMap<UnitId, Fx>,
    placed: usize,
    rejected: usize,
    gathering: usize,
    unloads: usize,
    manual: usize,
    unloaded: u32,
    paid_ticks: usize,
    refunds: usize,
    rallied: usize,
    short_ticks: u32,
    powered_up: u32,
    /// Player-ticks in which a base went up a level, and down to level 1.
    levelled_up: u32,
    levelled_down: u32,
    queued: usize,
    queue_started: usize,
    harvest_orders: usize,
    unload_orders: usize,
    produced: usize,
    shots: usize,
    /// Shells that came down, and those of them the ground caught short of their aim.
    landings: usize,
    caught: usize,
    hits: usize,
    units_lost: usize,
    buildings_lost: usize,
    turret_shots: usize,
    /// Shots at a target beyond the weapon's own range: only high ground reaches that far.
    downhill_shots: usize,
    walls_placed: usize,
    walls_paid: u32,
    attacks: usize,
    attack_moves: usize,
    guards: usize,
    chasing: usize,
    wrecks_cleared: usize,
    wrecks_left: usize,
    defeats: usize,
    threatened: usize,
    fled: usize,
    storms: usize,
    storm_hits: usize,
}

impl Tally {
    /// Storms forming, and the units in a storm's reach that lost health when it hit.
    fn storms(&mut self, world: &World, before: &Before) {
        let (Some(storm), Some(stats)) = (world.storm(), world.rules().storm.as_ref()) else {
            return;
        };
        let tick = world.tick() - 1;
        self.storms += usize::from(storm.formed == tick);
        if (tick - storm.formed).is_multiple_of(u64::from(stats.interval)) {
            self.storm_hits += before
                .kept(world)
                .filter(|(was, unit)| {
                    unit.health < was.health && (unit.pos - storm.pos).length() <= stats.radius
                })
                .count();
        }
    }

    fn check_storms(&self) {
        // 15 s of calm before each 20 s storm: three in 100 s.
        assert_eq!(self.storms, 3, "storms formed");
        assert!(self.storm_hits > 5, "{} storm hits", self.storm_hits);
    }

    /// Power shortages, and producers paying as they go.
    fn power(&mut self, world: &World, before: &Before) {
        for p in 0..PLAYERS {
            let short = world.power(PlayerId(p)).is_short();
            self.short_ticks += u32::from(short);
            self.powered_up += u32::from(before.short[usize::from(p)] && !short);
        }
        for b in world.buildings() {
            if before
                .spent
                .get(&b.id)
                .is_some_and(|&spent| b.production.spent > spent)
            {
                self.paid_ticks += 1;
            }
        }
    }

    /// Shots, hits on units, and attack, attack-move and guard orders taking effect.
    fn combat(&mut self, world: &World, before: &Before) {
        let new_shots = || {
            (world.projectiles().iter())
                .filter(|p| before.projectiles.binary_search(&p.id.0).is_err())
        };
        self.shots += new_shots().count();
        // Shots fired from a turret's tile (units never stand on a building).
        self.turret_shots += new_shots()
            .filter(|p| {
                let (x, y) = p.from.tile();
                world.building_at(x, y).is_some_and(|b| b.kind == TURRET)
            })
            .count();
        self.downhill_shots += new_shots()
            .filter(|p| {
                let range = world.rules().weapon(p.weapon).expect("fired").range;
                let (dx, dy) = (p.aim.x - p.from.x, p.aim.y - p.from.y);
                let sq = |v: Fx| i64::from(v.raw()) * i64::from(v.raw());
                sq(dx) + sq(dy) > sq(range)
            })
            .count();
        for (was, unit) in before.kept(world) {
            self.hits += usize::from(unit.health < was.health);
            self.chasing += usize::from(
                matches!(
                    unit.order,
                    Some(Order::Attack(_)) | Some(Order::AttackMove(_))
                ) && unit.aim.is_some()
                    && unit.target.is_some(),
            );
            if unit.order != was.order {
                match unit.order {
                    Some(Order::Attack(_)) => self.attacks += 1,
                    Some(Order::AttackMove(_)) => self.attack_moves += 1,
                    Some(Order::Guard(_)) => self.guards += 1,
                    _ => {}
                }
            }
        }
    }

    /// Losses, their events and wrecks, and hits on buildings. Every loss and nothing else
    /// has an event, in id order, units before buildings, and leaves a wreck.
    fn losses(&mut self, world: &World, before: &Before) {
        let lost: Vec<UnitId> = (before.units.iter())
            .filter(|u| world.unit(u.id).is_none())
            .map(|u| u.id)
            .collect();
        self.units_lost += lost.len();
        let lost_buildings: Vec<BuildingId> = (before.buildings.iter())
            .filter(|(id, _)| world.building(*id).is_none())
            .map(|&(id, _)| id)
            .collect();
        let (mut unit_events, mut building_events, mut new_wrecks) = (vec![], vec![], vec![]);
        for event in world.events() {
            match *event {
                Event::UnitDestroyed { unit, wreck, .. } => {
                    assert!(building_events.is_empty(), "units first");
                    unit_events.push(unit);
                    new_wrecks.push(wreck.expect("units leave wrecks"));
                }
                Event::BuildingDestroyed {
                    building, wreck, ..
                } => {
                    building_events.push(building);
                    new_wrecks.push(wreck.expect("buildings leave ruins"));
                }
                Event::PlayerDefeated { player } => {
                    assert!(matches!(world.standing(player), Standing::Defeated { .. }));
                    self.defeats += 1;
                }
                Event::ShellLanded {
                    projectile,
                    height,
                    pos,
                } => {
                    let gone = world
                        .projectiles()
                        .binary_search_by_key(&projectile, |p| p.id);
                    assert!(gone.is_err(), "a shell that landed flies no more");
                    self.landings += 1;
                    self.caught += usize::from(height == world.map().height_at(pos));
                }
            }
        }
        let landed = |id: u32| {
            world
                .events()
                .iter()
                .any(|e| matches!(e, Event::ShellLanded { projectile, .. } if projectile.0 == id))
        };
        for &id in &before.projectiles {
            let flying = world
                .projectiles()
                .binary_search_by_key(&id, |p| p.id.0)
                .is_ok();
            assert!(flying || landed(id), "shell {id} vanished without landing");
        }
        assert_eq!(unit_events, lost);
        assert_eq!(building_events, lost_buildings);
        self.wrecks_left += new_wrecks.len();
        self.wrecks_cleared += (before.wrecks.iter())
            .filter(|id| world.wrecks().binary_search_by_key(id, |w| &w.id).is_err())
            .count();
        let ids: Vec<WreckId> = world.wrecks().iter().map(|w| w.id).collect();
        assert!(ids.is_sorted(), "wrecks sorted by id");
        assert!(new_wrecks.iter().all(|id| ids.contains(id)));
        for &(id, health) in &before.buildings {
            match world.building(id) {
                None => self.buildings_lost += 1,
                Some(b) => self.hits += usize::from(b.health < health),
            }
        }
    }

    /// Harvesters note threats, and gathering ones in a fresh threat head for safety.
    fn threats(&mut self, world: &World, before: &Before) {
        self.threatened += usize::from(!world.threats().is_empty());
        for unit in world.units() {
            let (Some(was), Some(now)) = (before.was(unit), unit.harvest) else {
                continue;
            };
            let fresh = |t: &&Threat| {
                t.owner == unit.owner && t.seen + 2 >= world.tick() && t.covers(was.pos)
            };
            if was.harvest.is_some_and(|h| h.job == Job::Gather)
                && matches!(now.job, Job::Return(_) | Job::Rest(_))
                && now.cargo < 100
                && world.threats().iter().any(|t| fresh(&t))
            {
                self.fled += 1;
            }
        }
    }

    /// Refunds, units rolling out (some to a rally point), buildings and walls placed, and
    /// bases going up and down a level.
    fn production(&mut self, world: &World, before: &Before) {
        for (p, &was) in (0..PLAYERS).zip(&before.levels) {
            let now = world.base_level(PlayerId(p));
            self.levelled_up += u32::from(now > was);
            self.levelled_down += u32::from(now < was);
        }
        // A cancel that gave money back: credits rose with no harvester unloading.
        let unloading = world
            .units()
            .iter()
            .any(|u| u.harvest.is_some_and(|h| matches!(h.job, Job::Unload(_))));
        if !unloading
            && (0..PLAYERS).any(|p| world.credits(PlayerId(p)) > before.credits[usize::from(p)])
        {
            self.refunds += 1;
        }
        let last_unit = before.units.last().map(|u| u.id);
        for unit in world.units() {
            if last_unit.is_none_or(|last| unit.id > last) {
                self.produced += 1;
                if unit.target.is_some() {
                    self.rallied += 1;
                }
            }
        }
        let added = (world.buildings().iter())
            .filter(|b| before.is_new_building(b.id))
            .count();
        self.placed += added;
        self.rejected += before.tried - added;
        for b in world.buildings() {
            if b.kind == WALL && before.is_new_building(b.id) {
                self.walls_placed += 1;
                // A harvester unloading in the same tick can leave more credits than before.
                let spent =
                    before.credits[usize::from(b.owner.0)].saturating_sub(world.credits(b.owner));
                self.walls_paid += u32::from(spent >= 10);
            }
        }
    }

    /// Harvesters gathering, unloading and taking orders, and harvesters sent to ore heading
    /// for the ordered tile right after the order.
    fn harvesting(&mut self, world: &World, before: &Before, commands: &[Command]) {
        for (was, unit) in before.kept(world) {
            if let (Some(a), Some(b)) = (was.harvest, unit.harvest) {
                if b.cargo > a.cargo {
                    self.gathering += 1;
                }
                if b.cargo < a.cargo {
                    self.unloaded += a.cargo - b.cargo;
                }
                if matches!(b.job, Job::Unload(_)) && !matches!(a.job, Job::Unload(_)) {
                    self.unloads += 1;
                }
                if b.job == Job::Manual && a.job != Job::Manual {
                    self.manual += 1;
                }
            }
        }
        for command in commands {
            if let Command::Order {
                units,
                order: Order::Harvest((x, y)),
                ..
            } = command
            {
                self.harvest_orders += units
                    .iter()
                    .filter_map(|&id| world.unit(id))
                    .filter(|u| u.target == Some(FxVec::tile_center(*x, *y)))
                    .count();
            }
        }
    }

    /// Orders queued and started in turn, and unload orders.
    fn queues(&mut self, world: &World, before: &Before) {
        for (was, unit) in before.kept(world) {
            self.queued += usize::from(!unit.queue.is_empty());
            // A queued order started: the queue shrank without being replaced.
            if unit.queue.len() + 1 == was.queue.len() && unit.queue[..] == was.queue[1..] {
                self.queue_started += 1;
            }
            if matches!(unit.order, Some(Order::Unload(_))) && was.order != unit.order {
                self.unload_orders += 1;
            }
        }
    }

    /// Units moving, finding paths, arriving or stopping short, and climbing.
    fn movement(&mut self, world: &World, before: &Before) {
        if world.units().iter().any(|u| u.pos != u.prev_pos) {
            self.moving_ticks += 1;
        }
        self.path_nodes += world.path_nodes_last_step();
        if world.path_queue().len() > 0 {
            self.carried_over += 1;
        }
        for (was, unit) in before.kept(world) {
            if unit.target.is_some() && unit.path.len() > 1 {
                self.detours += 1;
            }
            if was.target != unit.target && unit.target.is_some() {
                self.order_height
                    .insert(unit.id, world.map().height_at(unit.pos));
            }
            if let (Some(target), None) = (was.target, unit.target) {
                if unit.pos == target {
                    self.arrived += 1;
                } else {
                    // Unreachable target, or stopped short in a crowd.
                    self.short += 1;
                }
                // Arrived on another plateau level than the order was given on.
                let level = Fx::from_int(i32::from(Map::STEPS_PER_LEVEL));
                if let Some(start) = self.order_height.remove(&unit.id)
                    && (world.map().height_at(unit.pos) - start).abs() >= level
                {
                    self.climbs += 1;
                }
            }
        }
    }

    fn check_movement(&self, world: &World) {
        let Tally {
            moving_ticks,
            arrived,
            short,
            climbs,
            detours,
            path_nodes,
            carried_over,
            ..
        } = *self;
        assert!(moving_ticks > TICKS * 9 / 10, "{moving_ticks}");
        assert!(arrived > 20, "{arrived}");
        assert!(short > 20, "{short}");
        // Paths lead up and down ramps and around obstacles.
        assert!(climbs > 10, "{climbs}");
        assert!(
            detours > 1000,
            "{detours} unit-ticks on a path with corners"
        );
        assert!(path_nodes > 100_000, "{path_nodes}");
        // Some ticks run out of path budget and finish searches in a later tick.
        assert!(carried_over > 20, "{carried_over}");
        for unit in world.units() {
            let (tx, ty) = unit.pos.tile();
            assert!(world.map().is_passable(tx, ty), "{unit:?}");
            assert!(world.building_at(tx, ty).is_none(), "{unit:?}");
        }
    }

    /// Harvesters gather, unload and take orders; ore runs down and credits go up.
    fn check_harvesting(&self, world: &World, ore_at_start: u64) {
        let Tally {
            gathering,
            unloads,
            manual,
            queued,
            queue_started,
            harvest_orders,
            unload_orders,
            threatened,
            fled,
            ..
        } = *self;
        let ore_at_end = ore(world);
        let earned = self.unloaded;
        assert!(gathering > 500, "{gathering} harvester-ticks gathering");
        assert!(unloads > 15, "{unloads} unloads");
        assert!(manual > 10, "{manual} player orders to harvesters");
        // Orders queue up and start in turn; harvesters are sent to ore and to refineries.
        assert!(queued > 1000, "{queued} unit-ticks with orders queued");
        assert!(queue_started > 20, "{queue_started} queued orders started");
        assert!(harvest_orders > 5, "{harvest_orders} harvest orders");
        assert!(unload_orders > 5, "{unload_orders} unload orders");
        assert!(earned > 1500, "{earned} credits earned");
        assert!(
            ore_at_start - ore_at_end >= u64::from(earned),
            "{ore_at_start} -> {ore_at_end} ore, {earned} earned"
        );
        // Harvesters meet the enemy and keep away (M3-12).
        assert!(threatened > 500, "{threatened} ticks with threats");
        assert!(fled > 5, "{fled} harvesters fled");
    }

    /// Units fight: shots fly, land and hit, some caught by terrain, units and buildings are destroyed, and players'
    /// attack, attack-move and guard orders take effect, some of them chasing. Both bases
    /// are still in the fight at the end, and each player has explored more than it sees
    /// now, and not the whole map.
    fn check_combat(&self, world: &World) {
        let Tally {
            shots,
            landings,
            caught,
            turret_shots,
            downhill_shots,
            hits,
            units_lost,
            buildings_lost,
            wrecks_left,
            wrecks_cleared,
            attacks,
            attack_moves,
            guards,
            chasing,
            defeats,
            ..
        } = *self;
        assert!(shots > 400, "{shots} shots");
        // Every shell lands but the few still flying at the end (and `shots` misses those that
        // land in the tick they are fired); terrain catches some (M3-10).
        assert!(
            landings + 20 > shots,
            "{landings} landings of {shots} shots"
        );
        assert!(caught > 5, "{caught} shells caught by terrain");
        // Turrets are placed and fire (M3-16).
        assert!(turret_shots > 10, "{turret_shots} turret shots");
        // High ground lengthens the reach downhill (M3-09).
        assert!(downhill_shots > 5, "{downhill_shots} shots beyond range");
        assert!(hits > shots / 2, "{hits} hits");
        assert!(units_lost > 20, "{units_lost} units destroyed");
        assert!(buildings_lost > 0, "no building destroyed");
        assert_eq!(wrecks_left, units_lost + buildings_lost);
        assert!(wrecks_cleared > 10, "{wrecks_cleared} wrecks cleared");
        assert!(
            world.wrecks().len() < wrecks_left,
            "{} wrecks remain",
            world.wrecks().len()
        );
        assert!(attacks > 10, "{attacks} attack orders started");
        assert_eq!(defeats, 0);
        assert_eq!(world.outcome(), None);
        for player in 0..PLAYERS {
            assert_eq!(world.standing(PlayerId(player)), Standing::Playing);
        }
        for player in 0..PLAYERS {
            let vision = world.vision(PlayerId(player)).expect("owns things");
            let count = |s: Sight| vision.tiles().iter().filter(|&&t| t == s).count();
            let (unexplored, explored, visible) = (
                count(Sight::Unexplored),
                count(Sight::Explored),
                count(Sight::Visible),
            );
            assert!(
                visible > 100 && explored > visible && unexplored > 100,
                "player {player}: {visible} visible, {explored} explored, {unexplored} unexplored"
            );
        }
        assert!(attack_moves > 5, "{attack_moves} attack-moves started");
        assert!(guards > 10, "{guards} guards started");
        assert!(chasing > 1000, "{chasing} unit-ticks chasing");
    }

    /// Producers pay as they go, units roll out (some to a rally point), cancels refund;
    /// players run short of power for a while and placing a plant ends it; bases grow from
    /// ready buildings, and many placements break a rule or have none ready.
    fn check_production(&self) {
        let Tally {
            paid_ticks,
            produced,
            walls_placed,
            walls_paid,
            rallied,
            refunds,
            short_ticks,
            powered_up,
            placed,
            rejected,
            levelled_up,
            ..
        } = *self;
        // (Fewer since M3-01: producers can be destroyed.)
        assert!(paid_ticks > 1000, "{paid_ticks} producer-ticks paid");
        // (Lower since M3-12: harvesters keep away from the fighting, which here is everywhere.)
        assert!(produced > 15, "{produced} units produced");
        // Walls are placed and paid for at once (M3-17).
        assert!(walls_placed > 2, "{walls_placed} walls placed");
        assert!(walls_paid > 0, "{walls_paid} of {walls_placed} walls paid");
        assert!(rallied > 10, "{rallied} units sent to a rally point");
        // (Fewer seen since M3-12: harvesters fleeing to unload hide refunds from this count.)
        assert!(refunds > 10, "{refunds} refunds");
        assert!(
            short_ticks > 100,
            "{short_ticks} player-ticks short of power"
        );
        assert!(powered_up > 0, "nobody placed a plant");
        // Upgrades are made like anything else (#30).
        assert!(levelled_up > 0, "no base went up a level");
        assert!(placed > 2, "{placed} placed");
        assert!(rejected > 100, "{rejected} rejected");
    }
}
