//! How strong one computer player is against another (#86): AI against AI on generated starts,
//! each played twice with the sides swapped, and how often the first one wins.
//!
//! `cargo run --release -p game-setup --example ai_match -- [--seeds <N>] [--from <seed>]
//! [--ticks <N>] [--against <AI>] [<AI>...]` plays each AI (the shipped hard level if none is
//! named) against the `--against` one: by default `plain_ai.ron` beside this file, which plays
//! as the AI did before #86. An `<AI>` is a level of the shipped `ai.ron` (`easy`, `medium`,
//! `hard`) or a file with the settings of one, like `plain_ai.ron`. An even match scores 50%.

mod soak;

use game_core::ai::{Ai, AiConfig};
use game_core::{PlayerId, Rules};
use game_data::Difficulty;

/// Seeds played unless `--seeds` says otherwise.
const DEFAULT_SEEDS: u64 = 40;
/// Ticks a game lasts unless `--ticks` says otherwise: 20 minutes at 20 ticks a second.
const DEFAULT_TICKS: u32 = 24_000;
/// The default opponent.
const PLAIN_AI: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/plain_ai.ron");

/// The settings `ai` names, for `rules`: a level of the shipped `ai.ron`, or a file's.
fn load(ai: &str, rules: &Rules) -> Result<AiConfig, String> {
    if let Some(level) = Difficulty::from_name(ai) {
        let levels = game_data::load_shipped_ai(rules).map_err(|e| e.to_string())?;
        return Ok(levels.get(level).clone());
    }
    let text = std::fs::read_to_string(ai).map_err(|e| format!("{ai}: {e}"))?;
    let def = game_data::parse_ai_def(ai, &text).map_err(|e| format!("{ai}: {e}"))?;
    game_data::to_ai_config(&def, rules).map_err(|e| format!("{ai}: {e}"))
}

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let (mut seeds, mut from, mut ticks) = (DEFAULT_SEEDS, 0, DEFAULT_TICKS);
    let mut against = PLAIN_AI.to_owned();
    let mut named: Vec<String> = Vec::new();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        let number = |v: String| v.parse().map_err(|_| format!("not a number: {v}"));
        match arg.as_str() {
            "--seeds" => seeds = number(value()?)?,
            "--from" => from = number(value()?)?,
            "--ticks" => {
                ticks = u32::try_from(number(value()?)?).map_err(|e| e.to_string())?;
            }
            "--against" => against = value()?,
            _ => named.push(arg),
        }
    }
    if named.is_empty() {
        named.push(Difficulty::Hard.name().to_owned());
    }
    let rules = game_data::load_shipped_rules().map_err(|e| e.to_string())?;
    let other = load(&against, &rules)?;
    let games: Vec<(u64, PlayerId)> = (from..from + seeds)
        .flat_map(|seed| [(seed, PlayerId(0)), (seed, PlayerId(1))])
        .collect();
    for ai in &named {
        let config = load(ai, &rules)?;
        let results = soak::run_all(&games, |&(seed, me)| {
            let world = game_setup::start(seed, &rules).world;
            let mut ais: Vec<Ai> = (0..game_setup::PLAYERS)
                .map(PlayerId)
                .map(|p| Ai::new(p, if p == me { &config } else { &other }.clone()))
                .collect();
            soak::play(world, &mut ais, ticks, me, |_| ())
        });
        println!("{ai} {}", soak::summary(&results, None));
    }
    Ok(())
}
