//! Draws what is in the simulation's world: units ([`units`]), buildings ([`buildings`]),
//! explosions, wrecks and ruins ([`wrecks`]), shells and health bars ([`combat`]), and storms
//! ([`storm`]). Each reads [`crate::sim::Sim`] and keeps its models in step with it; none
//! changes the world.

pub mod buildings;
pub mod combat;
pub mod storm;
pub mod units;
pub mod wrecks;

/// A repeatable pseudo-random number in `[0, 1)` from `seed` and `i` (looks only).
pub(crate) fn jitter(seed: u32, i: u32) -> f32 {
    let mut x = seed.wrapping_mul(0x9E37_79B9) ^ i.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297A_2D39);
    x ^= x >> 15;
    #[expect(clippy::cast_precision_loss, reason = "24 bits fit a float exactly")]
    let v = (x >> 8) as f32 / (1u32 << 24) as f32;
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jitter_is_repeatable_and_spread() {
        assert_eq!(jitter(7, 3), jitter(7, 3));
        let values: Vec<f32> = (0..1000).map(|i| jitter(42, i)).collect();
        assert!(values.iter().all(|v| (0.0..1.0).contains(v)));
        let mean = values.iter().sum::<f32>() / 1000.0;
        assert!((mean - 0.5).abs() < 0.05, "{mean}");
        assert_ne!(jitter(1, 0), jitter(2, 0));
    }
}
