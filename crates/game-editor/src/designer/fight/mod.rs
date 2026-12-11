//! The designer's test fight (X-20): N units of one type against N of another on a small flat
//! arena, run by the simulation itself with the rules as the designer has them (saved or
//! not). No Bevy here: [`Fight::new`] sets the arena up, [`orders`] gives each step's
//! commands, [`Fight::score`] and [`Fight::end`] read the world after a step. The live view
//! (`fight_view.rs`) steps the world in the editor's [`Sim`](game_client::sim::Sim);
//! `Fight::run` (tests) runs one to its end at once. Both give the same fight for the same seed:
//! the commands come only from the world.
//!
//! # The fight
//! Side 0 (player 0, the designed unit) stands in a block on the west, side 1 (player 1) on
//! the east, each unit nudged a little off its place by the seed. Every second, starting at
//! once, each side's idle armed units get an attack-move to the enemy nearest their middle,
//! so they close in, fight what they meet and go on until no enemy is left. It ends when a
//! side has no unit left (the other wins; none left at all is a draw), when no unit left on
//! either side is armed (a draw), or after [`TIME_LIMIT`] ticks (a draw).

use game_core::{Command, Fx, FxVec, Map, Order, PlayerId, Rng, Rules, TICKS_PER_SECOND, World};

/// The arena's size in tiles.
pub const ARENA: (i32, i32) = (40, 28);
/// The most units a side can have.
pub const MAX_COUNT: u32 = 20;
/// How long a fight may last: three minutes of game time.
pub const TIME_LIMIT: u64 = 3 * 60 * TICKS_PER_SECOND as u64;
/// Ticks between orders to idle units.
const ORDER_EVERY: u64 = TICKS_PER_SECOND as u64;
/// Where each side's block starts (its front column), in tiles from the west edge.
const FRONT: [i32; 2] = [10, 29];
/// Units per column of a block.
const COLUMN: u32 = 5;

/// What to fight: `count` units of `side[0]` against as many of `side[1]` (unit type names).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setup {
    pub side: [String; 2],
    pub count: u32,
    pub seed: u64,
}

/// One side's count, now or at the end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SideScore {
    /// Units still standing.
    pub alive: u32,
    /// Units destroyed.
    pub lost: u32,
    /// Health its units have left, summed.
    pub health: u64,
    /// Damage it dealt: the health the other side's units lost, the destroyed ones' included.
    pub dealt: u64,
}

/// Why a fight ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// This side has units left and the other none.
    Won(usize),
    /// Both sides were destroyed in the same step.
    BothDestroyed,
    /// Units are left, but none of them can fight.
    Unarmed,
    /// [`TIME_LIMIT`] reached with both sides standing.
    TimeUp,
}

/// A finished fight.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub end: End,
    /// Ticks run.
    pub ticks: u64,
    pub sides: [SideScore; 2],
}

/// Why a fight cannot be set up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetupError {
    /// The count is outside `1..=MAX_COUNT`.
    Count(u32),
    /// The rules have no unit type of this name.
    UnknownUnit(String),
}

impl std::fmt::Display for SetupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SetupError::Count(count) => {
                write!(f, "{count} units a side: from 1 to {MAX_COUNT}")
            }
            SetupError::UnknownUnit(name) => write!(f, "no unit type `{name}`"),
        }
    }
}

impl std::error::Error for SetupError {}

/// A fight's setup and the start it is scored against.
#[derive(Clone, Debug)]
pub struct Fight {
    pub setup: Setup,
    /// Each side's health at the start.
    start: [u64; 2],
}

/// The player each side is.
pub fn player(side: usize) -> PlayerId {
    PlayerId(if side == 0 { 0 } else { 1 })
}

impl Fight {
    /// The arena world for `setup` under `rules`, and the fight to score it.
    ///
    /// # Errors
    /// An unknown unit type, or a count outside `1..=MAX_COUNT`.
    pub fn new(rules: &Rules, setup: Setup) -> Result<(Fight, World), SetupError> {
        if !(1..=MAX_COUNT).contains(&setup.count) {
            return Err(SetupError::Count(setup.count));
        }
        let kinds = [0, 1].map(|s| rules.unit_kind(&setup.side[s]));
        let mut world = World::new(rules.clone(), Map::new(ARENA.0, ARENA.1), setup.seed);
        let mut rng = Rng::new(setup.seed);
        let mut start = [0; 2];
        for (side, kind) in kinds.into_iter().enumerate() {
            let kind = kind.ok_or_else(|| SetupError::UnknownUnit(setup.side[side].clone()))?;
            // Columns go back from the front, away from the enemy.
            let back = if side == 0 { -1 } else { 1 };
            for i in 0..setup.count {
                let (column, row) = (i / COLUMN, i % COLUMN);
                let rows = setup.count.min(COLUMN);
                // Two tiles apart, the block centred on the arena's middle row; tile units
                // are in thousandths here so the half-tile offsets stay whole.
                let x = 1000 * FRONT[side] + back * 2000 * column as i32 + 500;
                let y = 1000 * ARENA.1 / 2 + 2000 * row as i32 - 1000 * (rows as i32 - 1);
                let nudge = |rng: &mut Rng| rng.range(-300, 301);
                let at = FxVec::new(
                    Fx::from_ratio(x + nudge(&mut rng), 1000),
                    Fx::from_ratio(y + nudge(&mut rng), 1000),
                );
                world.spawn_unit(player(side), kind, at);
            }
            start[side] =
                u64::from(rules.unit(kind).map_or(0, |t| t.health)) * u64::from(setup.count);
        }
        Ok((Fight { setup, start }, world))
    }

    /// Runs the fight to its end at once (the live view's ticks give the same).
    ///
    /// # Errors
    /// As [`Fight::new`].
    #[cfg(test)]
    pub fn run(rules: &Rules, setup: Setup) -> Result<Report, SetupError> {
        let (fight, mut world) = Fight::new(rules, setup)?;
        loop {
            world.step(&orders(&world));
            if let Some(report) = fight.end(&world) {
                return Ok(report);
            }
        }
    }

    /// The sides' counts in `world` now.
    pub fn score(&self, world: &World) -> [SideScore; 2] {
        let mut sides = [SideScore::default(); 2];
        for unit in world.units() {
            if let Some(side) = (0..2).find(|&s| unit.owner == player(s)) {
                sides[side].alive += 1;
                sides[side].health += u64::from(unit.health);
            }
        }
        for side in 0..2 {
            sides[side].lost = self.setup.count.saturating_sub(sides[side].alive);
            let other = 1 - side;
            sides[side].dealt = self.start[other].saturating_sub(sides[other].health);
        }
        sides
    }

    /// The report, once the fight in `world` is over (see the module docs).
    pub fn end(&self, world: &World) -> Option<Report> {
        let sides = self.score(world);
        let end = match (sides[0].alive > 0, sides[1].alive > 0) {
            (false, false) => End::BothDestroyed,
            (true, false) => End::Won(0),
            (false, true) => End::Won(1),
            (true, true) if !world.units().iter().any(|u| armed(world, u)) => End::Unarmed,
            (true, true) if world.tick() >= TIME_LIMIT => End::TimeUp,
            (true, true) => return None,
        };
        Some(Report {
            end,
            ticks: world.tick(),
            sides,
        })
    }
}

fn armed(world: &World, unit: &game_core::Unit) -> bool {
    world
        .rules()
        .unit(unit.kind)
        .is_some_and(|t| t.weapon.is_some())
}

/// The commands for `world`'s next step: on every [`ORDER_EVERY`]th tick, each side's idle
/// armed units attack-move to the enemy unit nearest their middle (the lowest id of equals).
pub fn orders(world: &World) -> Vec<Command> {
    if !world.tick().is_multiple_of(ORDER_EVERY) {
        return Vec::new();
    }
    let mut commands = Vec::new();
    for side in 0..2 {
        let (me, them) = (player(side), player(1 - side));
        let idle: Vec<_> = (world.units().iter())
            .filter(|u| u.owner == me && u.order.is_none() && armed(world, u))
            .collect();
        if idle.is_empty() {
            continue;
        }
        let n = i32::try_from(idle.len()).unwrap_or(i32::MAX);
        let sum = idle
            .iter()
            .fold(FxVec::new(Fx::ZERO, Fx::ZERO), |s, u| s + u.pos);
        let middle = FxVec::new(Fx::from_raw(sum.x.raw() / n), Fx::from_raw(sum.y.raw() / n));
        let target = (world.units().iter())
            .filter(|u| u.owner == them)
            .min_by_key(|u| ((u.pos - middle).length(), u.id));
        if let Some(target) = target {
            commands.push(Command::Order {
                player: me,
                units: idle.iter().map(|u| u.id).collect(),
                order: Order::AttackMove(target.pos),
                queue: false,
            });
        }
    }
    commands
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> Rules {
        game_data::load_shipped_rules().expect("shipped rules")
    }

    fn setup(a: &str, b: &str, count: u32, seed: u64) -> Setup {
        Setup {
            side: [a.to_owned(), b.to_owned()],
            count,
            seed,
        }
    }

    #[test]
    fn a_fight_runs_to_the_same_result_every_time() {
        let rules = rules();
        let health = u64::from(
            rules
                .unit(rules.unit_kind("tank").expect("shipped"))
                .expect("shipped")
                .health,
        );
        let first = Fight::run(&rules, setup("tank", "tank", 5, 7)).expect("runs");
        assert_ne!(
            first.end,
            End::TimeUp,
            "tanks meet and fight it out: {first:?}"
        );
        assert_eq!(
            Fight::run(&rules, setup("tank", "tank", 5, 7)),
            Ok(first.clone())
        );

        // The report adds up: every unit is standing or lost, and what one side dealt is
        // what the other lost in health.
        for (side, s) in first.sides.iter().enumerate() {
            assert_eq!(s.alive + s.lost, 5);
            let other = first.sides[1 - side];
            assert_eq!(s.dealt, 5 * health - other.health, "{first:?}");
        }
        assert!(first.sides.iter().all(|s| s.dealt > 0), "both sides fire");

        // Another seed is another fight, but just as repeatable.
        let other = Fight::run(&rules, setup("tank", "tank", 5, 8)).expect("runs");
        assert_eq!(Fight::run(&rules, setup("tank", "tank", 5, 8)), Ok(other));
    }

    #[test]
    fn the_stronger_side_wins() {
        let mut rules = rules();
        let tank = rules.unit_kind("tank").expect("shipped");
        // A copy of the tank with three times the health, as the designer would make it.
        let mut strong = rules.unit(tank).expect("shipped").clone();
        strong.name = "strong_tank".to_owned();
        strong.health *= 3;
        rules.units.push(strong);
        rules.validate().expect("still valid");
        let report = Fight::run(&rules, setup("strong_tank", "tank", 4, 1)).expect("runs");
        assert_eq!(report.end, End::Won(0), "{report:?}");
        assert_eq!(report.sides[1].alive, 0);
        assert!(report.ticks < TIME_LIMIT);
    }

    #[test]
    fn unarmed_units_end_in_a_draw_at_once() {
        let report = Fight::run(&rules(), setup("harvester", "harvester", 3, 1)).expect("runs");
        assert_eq!(report.end, End::Unarmed);
        assert_eq!(report.ticks, 1);
    }

    #[test]
    fn a_bad_setup_is_refused() {
        let rules = rules();
        let refused = |setup| Fight::new(&rules, setup).map(drop).expect_err("refused");
        assert_eq!(
            refused(setup("tank", "nothing", 3, 1)),
            SetupError::UnknownUnit("nothing".into())
        );
        assert_eq!(refused(setup("tank", "tank", 0, 1)), SetupError::Count(0));
        assert_eq!(
            refused(setup("tank", "tank", MAX_COUNT + 1, 1)),
            SetupError::Count(MAX_COUNT + 1)
        );
        let (_, world) = Fight::new(&rules, setup("tank", "tank", MAX_COUNT, 1)).expect("fits");
        assert_eq!(world.units().len(), 2 * MAX_COUNT as usize);
    }
}

#[cfg(test)]
mod counters;
