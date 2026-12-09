//! Tools for looking at the game rather than playing it: the performance overlay ([`perf`],
//! F3), the debug keys that switch rendering features off ([`diag`]), the debug and tweak
//! panel ([`panel`], F1) and the rendering benchmark ([`bench`], `--bench`).

pub mod bench;
pub mod diag;
pub mod panel;
pub mod perf;
