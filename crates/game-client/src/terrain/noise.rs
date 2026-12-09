//! Small float value noise for visual variation. Client-side only: the simulation never sees it.

/// Hashes an integer cell and a seed to 32 well-mixed bits.
fn hash(x: i32, y: i32, seed: u32) -> u32 {
    let mut h = x.cast_unsigned().wrapping_mul(0x8da6_b343)
        ^ y.cast_unsigned().wrapping_mul(0xd816_3841)
        ^ seed.wrapping_mul(0x9e37_79b9);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    h
}

/// Hash of an integer cell to `0.0..1.0`.
#[expect(clippy::cast_precision_loss, reason = "24 bits fit an f32 exactly")]
pub fn cell(x: i32, y: i32, seed: u32) -> f32 {
    (hash(x, y, seed) & 0x00ff_ffff) as f32 / 16_777_216.0
}

fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// Value noise in `0.0..1.0`. With periods `> 0` it repeats every `period.0` units along x
/// and `period.1` along y, for tileable textures; `0` means no repetition.
#[expect(clippy::cast_possible_truncation, reason = "floored noise coordinates")]
pub fn value(x: f32, y: f32, seed: u32, period: (i32, i32)) -> f32 {
    let (fx, fy) = (x.floor(), y.floor());
    let (ix, iy) = (fx as i32, fy as i32);
    let (tx, ty) = (smooth(x - fx), smooth(y - fy));
    let wrap = |v: i32, p: i32| if p > 0 { v.rem_euclid(p) } else { v };
    let at = |dx: i32, dy: i32| cell(wrap(ix + dx, period.0), wrap(iy + dy, period.1), seed);
    let top = at(0, 0) + (at(1, 0) - at(0, 0)) * tx;
    let bottom = at(0, 1) + (at(1, 1) - at(0, 1)) * tx;
    top + (bottom - top) * ty
}

/// Fractal value noise in `0.0..1.0`: `octaves` layers, each at twice the frequency and half
/// the amplitude of the one before. Periods as for [`value`], for the first octave (every
/// later octave fits them).
pub fn fbm(x: f32, y: f32, octaves: u32, seed: u32, period: (i32, i32)) -> f32 {
    let (mut sum, mut amp, mut freq, mut norm) = (0.0, 1.0, 1.0, 0.0);
    let mut p = period;
    for o in 0..octaves {
        sum += value(x * freq, y * freq, seed.wrapping_add(o * 7919), p) * amp;
        norm += amp;
        amp *= 0.5;
        freq *= 2.0;
        p = (p.0 * 2, p.1 * 2);
    }
    sum / norm
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_stays_in_range_and_is_repeatable() {
        for i in 0..500 {
            let (x, y) = (i as f32 * 0.37 - 40.0, i as f32 * 0.91 - 7.0);
            for v in [
                value(x, y, 3, (0, 0)),
                fbm(x, y, 4, 3, (0, 0)),
                cell(i, -i, 9),
            ] {
                assert!((0.0..1.0).contains(&v), "{v}");
            }
            assert_eq!(fbm(x, y, 4, 3, (0, 0)), fbm(x, y, 4, 3, (0, 0)));
        }
    }

    #[test]
    fn periodic_noise_wraps() {
        for i in 0..50 {
            let (x, y) = (i as f32 * 0.43, i as f32 * 0.17);
            let a = fbm(x, y, 3, 5, (8, 4));
            let b = fbm(x + 8.0, y - 12.0, 3, 5, (8, 4));
            assert!((a - b).abs() < 1e-5, "{a} vs {b}");
        }
    }
}
