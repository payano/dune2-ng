//! Which research is worth having (#28): AI against AI on generated starts, one side with an
//! upgrade, the other without, and how often the upgraded side wins.
//!
//! `cargo run --release -p game-setup --example research_soak -- [--seeds <N>] [--ticks <N>]
//! [--lead <credits>] [<upgrade>...]` plays every named upgrade (all of them if none is
//! named) on seeds `0..N`, each seed twice with the sides swapped so the map's own bias
//! cancels out. `--lead` gives one side extra starting credits, the leader, and plays three
//! cases: no research, the leader researches, the trailer researches; it tells whether an
//! upgrade widens a lead (snowballs) or helps close one.
//!
//! There is no research in the simulation yet (X-06, #32), so an upgrade is emulated in data:
//! the upgraded side builds `factory_up` and `gun_turret_up` instead of `factory` and
//! `gun_turret`; those copies make and are copies of the shipped units and weapons with the
//! upgrade applied (`tank_up` firing `cannon_up`, ...). The starting group is not upgraded.
//! Research is paid as a debt taken from the side's credits before each tick until paid, so
//! a 600-credit research delays that side's first buildings as buying it early would.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use game_core::ai::{Ai, AiConfig};
use game_core::{Event, Outcome, PlayerId, Rules};
use game_data::{
    AiFile, BuildingsFile, Decimal, UnitsFile, WeaponsFile, parse_ai, parse_buildings, parse_units,
    parse_weapons,
};

/// Seeds played unless `--seeds` says otherwise.
const DEFAULT_SEEDS: u64 = 12;
/// Ticks a game lasts unless `--ticks` says otherwise: 20 minutes at 20 ticks a second.
const DEFAULT_TICKS: u32 = 24_000;
/// The suffix of the upgraded copies of types.
const UP: &str = "_up";
/// The buildings the upgraded side builds as its copies.
const COPIED_BUILDINGS: [&str; 2] = ["factory", "gun_turret"];

/// One change an upgrade makes to the upgraded copies.
#[derive(Clone, Copy)]
enum Effect {
    /// Health of these units, in percent of the shipped value.
    Health(&'static [&'static str], i64),
    /// Top speed of these units, in percent.
    Speed(&'static [&'static str], i64),
    /// Sight of these units, in tiles added.
    Sight(&'static [&'static str], i32),
    /// Range of this weapon, in percent.
    Range(&'static str, i64),
    /// Reload time of this weapon, in percent (lower fires faster).
    Reload(&'static str, i64),
    /// Damage of this weapon, in percent.
    Damage(&'static str, i64),
    /// This weapon's percentage against this armour, replaced.
    Versus(&'static str, &'static str, u32),
    /// Harvester load, in percent.
    Capacity(i64),
    /// Health of these buildings, in percent.
    BuildingHealth(&'static [&'static str], i64),
    /// How far from its aim point this arcing weapon's shell still hits, in percent.
    HitRadius(&'static str, i64),
    /// This unit's armour type, replaced.
    Armour(&'static str, &'static str),
}

/// A candidate research: its name, price in credits and effects.
struct Upgrade {
    name: &'static str,
    cost: u32,
    effects: &'static [Effect],
}

/// Every armed unit type that ships.
const ARMED: &[&str] = &["tank", "raider", "lancer", "artillery"];

/// The candidates. `control` changes nothing: its result shows the method is fair (about 50%).
const UPGRADES: &[Upgrade] = &[
    Upgrade {
        name: "control",
        cost: 0,
        effects: &[],
    },
    Upgrade {
        name: "plating",
        cost: 600,
        effects: &[Effect::Health(ARMED, 120)],
    },
    Upgrade {
        name: "heavy_plating",
        cost: 600,
        effects: &[Effect::Health(&["tank"], 140), Effect::Speed(&["tank"], 80)],
    },
    Upgrade {
        name: "long_barrel",
        cost: 600,
        effects: &[Effect::Range("cannon", 120)],
    },
    Upgrade {
        name: "sabot",
        cost: 600,
        effects: &[Effect::Versus("cannon", "heavy", 100)],
    },
    Upgrade {
        name: "autoloader",
        cost: 600,
        effects: &[Effect::Reload("cannon", 80)],
    },
    Upgrade {
        name: "turbo",
        cost: 400,
        effects: &[
            Effect::Speed(&["raider"], 125),
            Effect::Damage("machine_gun", 120),
        ],
    },
    Upgrade {
        name: "rapid_rockets",
        cost: 500,
        effects: &[Effect::Reload("rockets", 70)],
    },
    Upgrade {
        name: "long_howitzer",
        cost: 500,
        effects: &[Effect::Range("howitzer", 125)],
    },
    Upgrade {
        name: "optics",
        cost: 400,
        effects: &[Effect::Sight(ARMED, 3)],
    },
    Upgrade {
        name: "turret_range",
        cost: 500,
        effects: &[Effect::Range("turret_cannon", 125)],
    },
    Upgrade {
        name: "turret_armour",
        cost: 500,
        effects: &[Effect::BuildingHealth(&["gun_turret"], 150)],
    },
    Upgrade {
        name: "big_hopper",
        cost: 600,
        effects: &[Effect::Capacity(140)],
    },
    Upgrade {
        name: "guided_shells",
        cost: 500,
        effects: &[Effect::HitRadius("howitzer", 200)],
    },
    Upgrade {
        name: "tandem_warheads",
        cost: 500,
        effects: &[Effect::Versus("rockets", "light", 70)],
    },
    Upgrade {
        name: "reactive_armour",
        cost: 500,
        effects: &[
            Effect::Armour("raider", "heavy"),
            Effect::Speed(&["raider"], 80),
        ],
    },
];

/// The shipped data files, read once.
#[derive(Clone)]
struct Data {
    units: UnitsFile,
    buildings: BuildingsFile,
    weapons: WeaponsFile,
    ai: AiFile,
}

impl Data {
    fn shipped() -> Result<Data, String> {
        let dir = game_data::find_data_dir().ok_or("no assets/data folder")?;
        let read = |name: &str| {
            std::fs::read_to_string(dir.join(name)).map_err(|e| format!("{name}: {e}"))
        };
        Ok(Data {
            units: parse_units(&read(game_data::UNITS_FILE)?).map_err(|e| e.to_string())?,
            buildings: parse_buildings(&read(game_data::BUILDINGS_FILE)?)
                .map_err(|e| e.to_string())?,
            weapons: parse_weapons(&read(game_data::WEAPONS_FILE)?).map_err(|e| e.to_string())?,
            ai: parse_ai(&read(game_data::AI_FILE)?).map_err(|e| e.to_string())?,
        })
    }

    /// The rules with upgraded copies of the factory, the turret, what they make and fire,
    /// and the build orders of a plain and an upgraded side.
    fn with_copies(&self, upgrade: &Upgrade) -> Result<(Rules, AiConfig, AiConfig), String> {
        let mut data = self.clone();
        let up = |name: &str| format!("{name}{UP}");
        let weapons: Vec<_> = data
            .weapons
            .weapons
            .iter()
            .map(|w| {
                let mut w = w.clone();
                w.name = up(&w.name);
                w
            })
            .collect();
        data.weapons.weapons.extend(weapons);
        let units: Vec<_> = (data.units.units.iter())
            .filter(|u| u.build.as_ref().is_some_and(|b| b.at == "factory"))
            .map(|u| {
                let mut u = u.clone();
                u.name = up(&u.name);
                u.weapon = u.weapon.as_deref().map(up);
                if let Some(build) = &mut u.build {
                    build.at = up(&build.at);
                }
                u
            })
            .collect();
        data.units.units.extend(units);
        let buildings: Vec<_> = (data.buildings.buildings.iter())
            .filter(|b| COPIED_BUILDINGS.contains(&b.name.as_str()))
            .map(|b| {
                let mut b = b.clone();
                b.name = up(&b.name);
                b.weapon = b.weapon.as_deref().map(up);
                b
            })
            .collect();
        data.buildings.buildings.extend(buildings);
        for effect in upgrade.effects {
            data.apply(*effect)?;
        }
        let rules = game_data::to_rules(&data.units, &data.buildings, &data.weapons)
            .map_err(|e| e.to_string())?;
        let plain = game_data::to_ai(&data.ai, &rules).map_err(|e| e.to_string())?;
        let mut ai = data.ai.clone();
        for b in &mut ai.build_order {
            if COPIED_BUILDINGS.contains(&b.as_str()) {
                *b = up(b);
            }
        }
        let upgraded = game_data::to_ai(&ai, &rules).map_err(|e| e.to_string())?;
        Ok((rules, plain, upgraded))
    }

    /// Applies `effect` to the upgraded copies.
    fn apply(&mut self, effect: Effect) -> Result<(), String> {
        match effect {
            Effect::Health(names, pct) => {
                for n in names {
                    let u = unit(&mut self.units, n)?;
                    u.health = percent_u32(u.health, pct);
                }
            }
            Effect::Speed(names, pct) => {
                for n in names {
                    let u = unit(&mut self.units, n)?;
                    u.speed = percent(u.speed, pct);
                }
            }
            Effect::Sight(names, add) => {
                for n in names {
                    unit(&mut self.units, n)?.sight += add;
                }
            }
            Effect::Range(n, pct) => {
                let w = weapon(&mut self.weapons, n)?;
                w.range = percent(w.range, pct);
            }
            Effect::Reload(n, pct) => {
                let w = weapon(&mut self.weapons, n)?;
                w.reload = percent(w.reload, pct);
            }
            Effect::Damage(n, pct) => {
                let w = weapon(&mut self.weapons, n)?;
                w.damage = percent_u32(w.damage, pct);
            }
            Effect::HitRadius(n, pct) => {
                let w = weapon(&mut self.weapons, n)?;
                let arc = w.arc.as_mut().ok_or(format!("{n} does not arc"))?;
                arc.hit_radius = percent(arc.hit_radius, pct);
            }
            Effect::Armour(n, armour) => unit(&mut self.units, n)?.armour = armour.into(),
            Effect::Versus(n, armour, value) => {
                weapon(&mut self.weapons, n)?
                    .versus
                    .insert(armour.into(), value);
            }
            Effect::Capacity(pct) => {
                let u = unit(&mut self.units, "harvester")?;
                let h = u.harvester.as_mut().ok_or("harvester has no load")?;
                h.capacity = percent_u32(h.capacity, pct);
            }
            Effect::BuildingHealth(names, pct) => {
                for n in names {
                    let name = format!("{n}{UP}");
                    let b = (self.buildings.buildings.iter_mut())
                        .find(|b| b.name == name)
                        .ok_or(name)?;
                    b.health = percent_u32(b.health, pct);
                }
            }
        }
        Ok(())
    }
}

/// The upgraded copy of unit type `name`.
fn unit<'a>(units: &'a mut UnitsFile, name: &str) -> Result<&'a mut game_data::UnitDef, String> {
    let name = format!("{name}{UP}");
    units.units.iter_mut().find(|u| u.name == name).ok_or(name)
}

/// The upgraded copy of weapon `name`.
fn weapon<'a>(
    weapons: &'a mut WeaponsFile,
    name: &str,
) -> Result<&'a mut game_data::WeaponDef, String> {
    let name = format!("{name}{UP}");
    weapons
        .weapons
        .iter_mut()
        .find(|w| w.name == name)
        .ok_or(name)
}

/// `value` times `pct` percent, to four fraction digits.
fn percent(value: Decimal, pct: i64) -> Decimal {
    let (units, scale) = value.parts();
    let at4 = units * 10i64.pow(Decimal::MAX_FRACTION_DIGITS as u32 - scale);
    Decimal::new(at4 * pct / 100, Decimal::MAX_FRACTION_DIGITS as u32)
}

fn percent_u32(value: u32, pct: i64) -> u32 {
    u32::try_from(i64::from(value) * pct / 100).expect("a sane percentage")
}

/// How one game went, seen from the upgraded side (`me`).
struct Game {
    /// 1 for a win, 0 for a loss, ½ for a draw or no result in time.
    score: f64,
    /// Credits' worth of the opponent's units and buildings destroyed, and of own lost.
    killed: u64,
    lost: u64,
    /// Seconds to the result, if any.
    seconds: Option<u32>,
}

/// One game: `upgraded` plays the upgraded build order (if any), `lead` gets `extra` credits.
struct Setup<'a> {
    seed: u64,
    ticks: u32,
    rules: &'a Rules,
    plain: &'a AiConfig,
    upgraded: &'a AiConfig,
    /// The upgraded side, or none for both plain.
    up_side: Option<PlayerId>,
    /// The research debt of the upgraded side.
    cost: u32,
    /// The side with extra credits, and how many.
    lead: Option<(PlayerId, u32)>,
    /// Whose view the result takes.
    me: PlayerId,
}

fn play(s: &Setup<'_>, values: &BTreeMap<String, u32>) -> Game {
    let mut world = game_setup::start(s.seed, s.rules).world;
    if let Some((p, extra)) = s.lead {
        world.set_credits(p, world.credits(p) + extra);
    }
    let mut ais: Vec<Ai> = (0..game_setup::PLAYERS)
        .map(|p| {
            let p = PlayerId(p);
            let config = if Some(p) == s.up_side {
                s.upgraded
            } else {
                s.plain
            };
            Ai::new(p, config.clone())
        })
        .collect();
    let mut debt = if s.up_side.is_some() { s.cost } else { 0 };
    let (mut killed, mut lost) = (0u64, 0u64);
    let mut seconds = None;
    for tick in 0..s.ticks {
        if let (Some(p), true) = (s.up_side, debt > 0) {
            let paid = debt.min(world.credits(p));
            world.set_credits(p, world.credits(p) - paid);
            debt -= paid;
        }
        let commands: Vec<_> = ais.iter_mut().flat_map(|ai| ai.think(&world)).collect();
        world.step(&commands);
        for event in world.events() {
            let (owner, name) = match event {
                Event::UnitDestroyed { owner, kind, .. } => {
                    (*owner, &s.rules.unit(*kind).expect("a unit type").name)
                }
                Event::BuildingDestroyed { owner, kind, .. } => (
                    *owner,
                    &s.rules.building(*kind).expect("a building type").name,
                ),
                _ => continue,
            };
            let value = u64::from(values.get(name.trim_end_matches(UP)).copied().unwrap_or(0));
            if owner == s.me {
                lost += value;
            } else {
                killed += value;
            }
        }
        if world.outcome().is_some() {
            seconds = Some(tick / 20);
            break;
        }
    }
    let score = match world.outcome() {
        Some(Outcome::Won(p)) if p == s.me => 1.0,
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

/// Credits' worth of each type, by its shipped name.
fn values(data: &Data) -> BTreeMap<String, u32> {
    let units = data.units.units.iter().map(|u| (&u.name, &u.build));
    let buildings = data.buildings.buildings.iter().map(|b| (&b.name, &b.build));
    units
        .chain(buildings)
        .map(|(n, b)| (n.clone(), b.as_ref().map_or(1000, |b| b.cost)))
        .collect()
}

/// Plays `setups` on all cores.
fn run_all(setups: &[Setup<'_>], values: &BTreeMap<String, u32>) -> Vec<Game> {
    let next = AtomicUsize::new(0);
    let mut out: Vec<Option<Game>> = (0..setups.len()).map(|_| None).collect();
    let cores = thread::available_parallelism().map_or(4, |n| n.get());
    let results = std::sync::Mutex::new(&mut out);
    thread::scope(|scope| {
        for _ in 0..cores {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(setup) = setups.get(i) else { break };
                    let game = play(setup, values);
                    results.lock().expect("no panics")[i] = Some(game);
                }
            });
        }
    });
    out.into_iter()
        .map(|g| g.expect("every game played"))
        .collect()
}

/// The summary line of `games`; with `base` (the same seeds and sides without the upgrade,
/// in the same order) also the mean change in score per game, which cancels the map's bias.
fn summary(games: &[Game], base: Option<&[Game]>) -> String {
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
fn mean_se(xs: &[f64]) -> (f64, f64) {
    let n = xs.len() as f64;
    let mean = xs.iter().sum::<f64>() / n;
    let var = xs.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0).max(1.0);
    (mean, (var / n).sqrt())
}

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let (mut seeds, mut ticks, mut lead) = (DEFAULT_SEEDS, DEFAULT_TICKS, None);
    let mut names = Vec::new();
    while let Some(arg) = args.next() {
        let mut number = |what: &str| -> Result<u64, String> {
            let n = args.next().ok_or(format!("{what} needs a number"))?;
            n.parse().map_err(|_| format!("not a number: {n}"))
        };
        match arg.as_str() {
            "--seeds" => seeds = number("--seeds")?,
            "--ticks" => ticks = u32::try_from(number("--ticks")?).map_err(|e| e.to_string())?,
            "--lead" => lead = Some(u32::try_from(number("--lead")?).map_err(|e| e.to_string())?),
            _ => names.push(arg),
        }
    }
    let data = Data::shipped()?;
    let values = values(&data);
    let chosen: Vec<&Upgrade> = if names.is_empty() {
        UPGRADES.iter().collect()
    } else {
        (names.iter())
            .map(|n| {
                UPGRADES
                    .iter()
                    .find(|u| u.name == n)
                    .ok_or(format!("no upgrade {n}"))
            })
            .collect::<Result<_, _>>()?
    };
    let sides = [PlayerId(0), PlayerId(1)];
    let base = (lead.is_none()).then(|| -> Result<Vec<Game>, String> {
        let (rules, plain, _) = data.with_copies(&UPGRADES[0])?;
        let setups: Vec<Setup<'_>> = (0..seeds)
            .flat_map(|seed| sides.map(|side| (seed, side)))
            .map(|(seed, side)| Setup {
                seed,
                ticks,
                rules: &rules,
                plain: &plain,
                upgraded: &plain,
                up_side: None,
                cost: 0,
                lead: None,
                me: side,
            })
            .collect();
        Ok(run_all(&setups, &values))
    });
    let base = base.transpose()?;
    if let Some(base) = &base {
        println!("{:14} {:9} {}", "baseline", "", summary(base, None));
    }
    for upgrade in chosen {
        let (rules, plain, upgraded) = data.with_copies(upgrade)?;
        let setup = |seed, side: PlayerId, up_side, lead: Option<u32>, me, cost| Setup {
            seed,
            ticks,
            rules: &rules,
            plain: &plain,
            upgraded: &upgraded,
            up_side,
            cost,
            lead: lead.map(|extra| (side, extra)),
            me,
        };
        let other = |p: PlayerId| PlayerId(1 - p.0);
        match lead {
            None => {
                let mut free = Vec::new();
                let mut paid = Vec::new();
                for seed in 0..seeds {
                    for side in sides {
                        free.push(setup(seed, side, Some(side), None, side, 0));
                        paid.push(setup(seed, side, Some(side), None, side, upgrade.cost));
                    }
                }
                let free = run_all(&free, &values);
                println!(
                    "{:14} free      {}",
                    upgrade.name,
                    summary(&free, base.as_deref())
                );
                if upgrade.cost > 0 {
                    let paid = run_all(&paid, &values);
                    println!(
                        "{:14} {:4} cr   {}",
                        upgrade.name,
                        upgrade.cost,
                        summary(&paid, base.as_deref())
                    );
                }
            }
            Some(extra) => {
                // Seen from the leader in every case.
                let mut cases: [(&str, Vec<Setup<'_>>); 3] = [
                    ("no research", vec![]),
                    ("leader has it", vec![]),
                    ("trailer has it", vec![]),
                ];
                for seed in 0..seeds {
                    for side in sides {
                        let l = Some(extra);
                        cases[0].1.push(setup(seed, side, None, l, side, 0));
                        cases[1]
                            .1
                            .push(setup(seed, side, Some(side), l, side, upgrade.cost));
                        cases[2].1.push(setup(
                            seed,
                            side,
                            Some(other(side)),
                            l,
                            side,
                            upgrade.cost,
                        ));
                    }
                }
                for (label, setups) in &cases {
                    let games = run_all(setups, &values);
                    println!(
                        "{:14} +{extra} {label:15} {}",
                        upgrade.name,
                        summary(&games, None)
                    );
                }
            }
        }
    }
    Ok(())
}
