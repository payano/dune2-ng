//! How long the start setup takes on generated maps, and the checksum of each starting world:
//! `cargo run --release -p game-setup --example setup_time -- [--seeds <N>] <side>...` sets up
//! the first `N` seeds (default 4) on square maps of each side with the default mix. Equal
//! checksums before and after a change show the change keeps every start as it was.

use std::time::Instant;

use game_core::map::mapgen::MapGenParams;

/// Seeds set up per side unless `--seeds` says otherwise.
const DEFAULT_SEEDS: u64 = 4;

fn main() -> Result<(), String> {
    let rules = game_data::load_shipped_rules().map_err(|e| e.to_string())?;
    let mut args = std::env::args().skip(1);
    let mut seeds = DEFAULT_SEEDS;
    let mut sides = Vec::new();
    while let Some(arg) = args.next() {
        if arg == "--seeds" {
            let n = args.next().ok_or("--seeds needs a count")?;
            seeds = n.parse().map_err(|_| format!("not a count: {n}"))?;
        } else {
            sides.push(
                arg.parse::<i32>()
                    .map_err(|_| format!("not a side: {arg}"))?,
            );
        }
    }
    if sides.is_empty() {
        return Err("usage: setup_time [--seeds <N>] <side>...".into());
    }
    for side in sides {
        for seed in 0..seeds {
            let params = MapGenParams {
                width: side,
                height: side,
                ..game_setup::default_params(seed)
            };
            let clock = Instant::now();
            let started = game_setup::start_with(&params, &rules).map_err(|e| e.to_string())?;
            let took = clock.elapsed();
            println!(
                "{side}×{side} seed {seed}: {:>5} ms, checksum {:016x}",
                took.as_millis(),
                started.world.checksum()
            );
        }
    }
    Ok(())
}
