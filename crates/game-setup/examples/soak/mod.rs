//! What the AI-against-AI examples share: playing a game, playing many on all cores, and the
//! summary of how they went.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use game_core::ai::Ai;
use game_core::{Event, Outcome, PlayerId, Rules, World};

/// How one game went, seen from one side (`me`).
pub struct Game {
    /// 1 for a win, 0 for a loss, ½ for a draw or no result in time.
    pub score: f64,
    /// Credits' worth of the opponent's units and buildings destroyed, and of own lost.
    pub killed: u64,
    pub lost: u64,
    /// Seconds to the result, if any.
    pub seconds: Option<u32>,
}

/// Credits' worth of each unit and building type, by name.
pub struct Prices(BTreeMap<String, u32>);

impl Prices {
    /// Worth of a type that cannot be made, in credits.
    const UNPRICED: u32 = 1000;

    pub fn of(rules: &Rules) -> Prices {
        let units = rules.units.iter().map(|u| (&u.name, u.recipe));
        let buildings = rules.buildings.iter().map(|b| (&b.name, b.recipe));
        let price = |(n, r): (&String, Option<game_core::Recipe>)| {
            (n.clone(), r.map_or(Self::UNPRICED, |r| r.cost))
        };
        Prices(units.chain(buildings).map(price).collect())
    }

    fn get(&self, name: &str) -> u64 {
        u64::from(self.0.get(name).copied().unwrap_or(0))
    }
}

/// Plays `ais` (in player order) in `world` for up to `ticks` or until it is decided, with
/// `before_tick` changing the world before each tick. The result is `me`'s.
pub fn play(
    mut world: World,
    ais: &mut [Ai],
    ticks: u32,
    me: PlayerId,
    mut before_tick: impl FnMut(&mut World),
) -> Game {
    let prices = Prices::of(world.rules());
    let (mut killed, mut lost) = (0u64, 0u64);
    let mut seconds = None;
    for tick in 0..ticks {
        before_tick(&mut world);
        let commands: Vec<_> = ais.iter_mut().flat_map(|ai| ai.think(&world)).collect();
        world.step(&commands);
        let rules = world.rules();
        for event in world.events() {
            let (owner, name) = match event {
                Event::UnitDestroyed { owner, kind, .. } => {
                    (*owner, &rules.unit(*kind).expect("a unit type").name)
                }
                Event::BuildingDestroyed { owner, kind, .. } => (
                    *owner,
                    &rules.building(*kind).expect("a building type").name,
                ),
                _ => continue,
            };
            if owner == me {
                lost += prices.get(name);
            } else {
                killed += prices.get(name);
            }
        }
        if world.outcome().is_some() {
            seconds = Some(tick / 20);
            break;
        }
    }
    let score = match world.outcome() {
        Some(Outcome::Won(p)) if p == me => 1.0,
        Some(Outcome::Won(_)) => 0.0,
        Some(Outcome::Draw) | None => 0.5,
    };
    Game {
        score,
        killed,
        lost,
        seconds,
    }
}

/// Plays every one of `setups` with `play`, on all cores; the results are in their order.
pub fn run_all<S: Sync>(setups: &[S], play: impl Fn(&S) -> Game + Sync) -> Vec<Game> {
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<Game>>> = Mutex::new(setups.iter().map(|_| None).collect());
    let cores = thread::available_parallelism().map_or(4, |n| n.get());
    thread::scope(|scope| {
        for _ in 0..cores {
            scope.spawn(|| {
                while let Some((i, setup)) = {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    setups.get(i).map(|s| (i, s))
                } {
                    let game = play(setup);
                    results.lock().expect("no panics")[i] = Some(game);
                }
            });
        }
    });
    (results.into_inner().expect("no panics").into_iter())
        .map(|g| g.expect("every game played"))
        .collect()
}

/// The summary line of `games`; with `base` (the same seeds and sides without the upgrade,
/// in the same order) also the mean change in score per game, which cancels the map's bias.
pub fn summary(games: &[Game], base: Option<&[Game]>) -> String {
    let n = games.len() as f64;
    let scores: Vec<f64> = games.iter().map(|g| g.score).collect();
    let wins = games.iter().filter(|g| g.score == 1.0).count();
    let losses = games.iter().filter(|g| g.score == 0.0).count();
    let killed: u64 = games.iter().map(|g| g.killed).sum();
    let lost: u64 = games.iter().map(|g| g.lost).sum();
    let ended: Vec<u32> = games.iter().filter_map(|g| g.seconds).collect();
    let mean_end = match u32::try_from(ended.len()) {
        Ok(count) if count > 0 => {
            let mean = ended.iter().sum::<u32>() / count;
            format!("{}:{:02}", mean / 60, mean % 60)
        }
        _ => "-".to_owned(),
    };
    let paired = base.map_or(String::new(), |base| {
        let diffs: Vec<f64> = games
            .iter()
            .zip(base)
            .map(|(g, b)| g.score - b.score)
            .collect();
        let (mean, se) = mean_se(&diffs);
        format!("  paired {:+5.1} ± {:3.1}", 100.0 * mean, 100.0 * se)
    });
    let (mean, se) = mean_se(&scores);
    format!(
        "score {:5.1}% ± {:3.1}  W/L/- {wins:3}/{losses:3}/{:3}  trade {:4.2}  end {mean_end}{paired}",
        100.0 * mean,
        100.0 * se,
        n as usize - wins - losses,
        killed as f64 / lost.max(1) as f64,
    )
}

/// The mean of `xs` and its standard error.
pub fn mean_se(xs: &[f64]) -> (f64, f64) {
    let n = xs.len() as f64;
    let mean = xs.iter().sum::<f64>() / n;
    let var = xs.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0).max(1.0);
    (mean, (var / n).sqrt())
}
