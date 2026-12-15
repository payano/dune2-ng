//! Determinism test: the guard for every later simulation change.
//!
//! A scenario is a rules table, a generated map, a world seed, a construction yard, a
//! refinery and a factory per player, starting credits, a set of spawned units (some of them
//! harvesters) and a command log (moves, attacks, attack-moves, guards, production orders,
//! cancels, rally points and building placements) generated up front from its own seed, like a
//! replay. Units of both players start mixed across the map, so they fight from the first
//! tick. Two worlds built from the same scenario must agree on [`World::checksum`] after
//! every tick; changing any seed must change it. A frozen hash of the whole checksum trace
//! catches changes between builds, platforms and optimisation levels (run the tests with
//! `--release` too).
//!
//! The rules table is in `rules`, the scenario and its command script in `scenario`, and the
//! checks that the script exercises every rule in `coverage`; this file runs the scenario
//! and holds the determinism checks and the frozen values.
//!
//! Uses only the crate's public API, as a peer or a replay player would.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "the whole crate is a test; clippy only exempts `#[test]` functions here"
)]

mod coverage;
mod rules;
mod scenario;

use game_core::World;
use scenario::{Scenario, TICKS};

/// Runs a scenario to the end and returns the checksum after every tick, plus the final world.
fn run(scenario: &Scenario) -> (Vec<u64>, World) {
    let (mut world, log) = scenario.build();
    let trace = log
        .iter()
        .map(|commands| {
            world.step(commands);
            world.checksum()
        })
        .collect();
    (trace, world)
}

/// Folds a checksum trace into one value (64-bit FNV-1a over the little-endian bytes).
fn fold(trace: &[u64]) -> u64 {
    trace
        .iter()
        .flat_map(|checksum| checksum.to_le_bytes())
        .fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        })
}

#[test]
fn same_scenario_gives_identical_checksums_every_tick() {
    let scenario = Scenario::base();
    let (trace_a, end_a) = run(&scenario);
    let (trace_b, end_b) = run(&scenario);
    for (tick, (a, b)) in trace_a.iter().zip(&trace_b).enumerate() {
        assert_eq!(a, b, "desync at tick {tick}");
    }
    assert_eq!(end_a.units(), end_b.units());
    assert_eq!(end_a.buildings(), end_b.buildings());
    assert_eq!(end_a.tick(), u64::try_from(TICKS).unwrap());
}

#[test]
fn a_world_resumed_from_a_copy_stays_in_step() {
    // A save game or a late-joining peer: a copy taken mid-run continues identically.
    let scenario = Scenario::base();
    let (trace, _) = run(&scenario);
    let (mut world, log) = scenario.build();
    for commands in &log[..TICKS / 2] {
        world.step(commands);
    }
    let mut resumed = world.clone();
    for (tick, commands) in log.iter().enumerate().skip(TICKS / 2) {
        resumed.step(commands);
        assert_eq!(resumed.checksum(), trace[tick], "tick {tick}");
    }
}

#[test]
fn any_different_seed_gives_different_checksums() {
    let (base, _) = run(&Scenario::base());

    // The world seed feeds the simulation's generator, which is part of every checksum.
    let mut other = Scenario::base();
    other.world_seed += 1;
    let (trace, _) = run(&other);
    for (tick, (a, b)) in base.iter().zip(&trace).enumerate() {
        assert_ne!(a, b, "world seed, tick {tick}");
    }

    // Another map or other player input ends in another state.
    let mut other = Scenario::base();
    other.map.seed += 1;
    assert_ne!(base.last(), run(&other).0.last(), "map seed");

    let mut other = Scenario::base();
    other.script_seed += 1;
    assert_ne!(base.last(), run(&other).0.last(), "script seed");
}

// Frozen: a failure means the simulation now computes something different for the same input.
// That is intended when a rule or the checksum layout changes on purpose (update the values in
// the same commit and say why); otherwise it is a determinism bug, for example a platform- or
// optimisation-dependent operation.
#[test]
fn checksum_trace_matches_frozen_value() {
    let (trace, _) = run(&Scenario::base());
    assert_eq!(trace.len(), TICKS);
    assert_eq!(
        trace.last().copied(),
        Some(0xbe33_828e_5954_8466),
        "final checksum"
    );
    assert_eq!(fold(&trace), 0x30bc_e273_ede5_2afe, "trace");
}
