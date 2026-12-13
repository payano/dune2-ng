//! The value parsers: the value after a flag ([`value`], [`path`], [`tile`]), a flag given
//! once ([`set_once`]) and the values themselves (seeds, frames, distances, pixels, tiles).
//! Shared with the editor program, which parses its own, smaller command line.

use std::ffi::OsString;
use std::path::PathBuf;

use game_data::Difficulty;

use super::ArgError;
use crate::camera::scale::RenderScale;
use crate::camera::{MAX_DISTANCE, MIN_DISTANCE};
use crate::terrain::LEVELS;

/// Takes the value that follows `flag`. An empty value or another option counts as missing,
/// so `--screenshot --windowed` is an error rather than a file named `--windowed`.
pub fn value(
    args: &mut impl Iterator<Item = OsString>,
    flag: &'static str,
) -> Result<OsString, ArgError> {
    match args.next() {
        Some(v) if !v.is_empty() && !v.as_encoded_bytes().starts_with(b"--") => Ok(v),
        _ => Err(ArgError::MissingValue(flag)),
    }
}

/// Takes the file path that follows `flag`.
pub fn path(
    args: &mut impl Iterator<Item = OsString>,
    flag: &'static str,
) -> Result<PathBuf, ArgError> {
    value(args, flag).map(PathBuf::from)
}

/// Takes the `X,Y` tile that follows `flag`.
pub fn tile(
    args: &mut impl Iterator<Item = OsString>,
    flag: &'static str,
) -> Result<(i32, i32), ArgError> {
    let raw = value(args, flag)?;
    parse_tile(&raw).ok_or_else(|| ArgError::InvalidTile(flag, lossy(&raw)))
}

/// Fills `slot` with `value`, or refuses an option given twice.
pub fn set_once<T>(slot: &mut Option<T>, value: T, flag: &'static str) -> Result<(), ArgError> {
    if slot.replace(value).is_some() {
        return Err(ArgError::Repeated(flag));
    }
    Ok(())
}

/// `value` as text, for an error.
pub(super) fn lossy(value: &OsString) -> String {
    value.to_string_lossy().into_owned()
}

/// Parses a number of frames, at least one.
pub fn parse_frames(value: OsString) -> Result<u32, ArgError> {
    value
        .to_str()
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|&n| n > 0)
        .ok_or_else(|| ArgError::InvalidFrames(lossy(&value)))
}

/// Parses a seed in decimal, or in hex after `0x`.
pub fn parse_seed(value: OsString) -> Result<u64, ArgError> {
    value
        .to_str()
        .and_then(|s| match s.strip_prefix("0x") {
            Some(hex) => u64::from_str_radix(hex, 16).ok(),
            None => s.parse().ok(),
        })
        .ok_or_else(|| ArgError::InvalidSeed(lossy(&value)))
}

/// Parses a difficulty level by its name.
pub(super) fn parse_difficulty(value: OsString) -> Result<Difficulty, ArgError> {
    value
        .to_str()
        .and_then(Difficulty::from_name)
        .ok_or_else(|| ArgError::InvalidDifficulty(lossy(&value)))
}

/// Parses a camera distance in tiles, from [`MIN_DISTANCE`] to [`MAX_DISTANCE`].
pub fn parse_zoom(value: OsString) -> Result<f32, ArgError> {
    value
        .to_str()
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|d| (MIN_DISTANCE..=MAX_DISTANCE).contains(d))
        .ok_or_else(|| ArgError::InvalidZoom(lossy(&value)))
}

/// Parses a compass direction in degrees.
pub(super) fn parse_yaw(value: OsString) -> Result<f32, ArgError> {
    value
        .to_str()
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|a| a.is_finite())
        .ok_or_else(|| ArgError::InvalidYaw(lossy(&value)))
}

/// Parses a terrain level of detail, below [`LEVELS`].
pub(super) fn parse_terrain_level(value: OsString) -> Result<usize, ArgError> {
    value
        .to_str()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&level| level < LEVELS)
        .ok_or_else(|| ArgError::InvalidTerrainLevel(lossy(&value)))
}

/// Parses a render scale: `auto` or a percentage from [`MIN_SCALE`] to 100.
pub(super) fn parse_render_scale(value: OsString) -> Result<RenderScale, ArgError> {
    match value.to_str() {
        Some("auto") => Ok(RenderScale::Auto),
        Some(s) => s
            .trim_end_matches('%')
            .parse::<u8>()
            .ok()
            .filter(|p| (MIN_SCALE..=100).contains(p))
            .map(RenderScale::Percent)
            .ok_or_else(|| ArgError::InvalidRenderScale(lossy(&value))),
        None => Err(ArgError::InvalidRenderScale(lossy(&value))),
    }
}

/// The lowest `--render-scale` percentage.
pub(super) const MIN_SCALE: u8 = 25;

/// Smallest and largest `--size` a bench renders at, in pixels a side (8K at most).
pub(super) const MIN_SIZE: u32 = 320;
pub(super) const MAX_SIZE: u32 = 7680;

/// Parses an image size like `3440x1440`, each side from [`MIN_SIZE`] to [`MAX_SIZE`].
pub(super) fn parse_size(value: OsString) -> Result<(u32, u32), ArgError> {
    value
        .to_str()
        .and_then(|s| s.split_once('x'))
        .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
        .filter(|&(w, h)| {
            [w, h]
                .iter()
                .all(|side| (MIN_SIZE..=MAX_SIZE).contains(side))
        })
        .ok_or_else(|| ArgError::InvalidSize(lossy(&value)))
}

/// Parses an `X,Y` pixel inside the screenshot.
#[expect(clippy::cast_precision_loss, reason = "screenshot sizes are small")]
pub fn parse_pick(value: OsString) -> Result<(f32, f32), ArgError> {
    let size = (
        crate::screenshot::WIDTH as f32,
        crate::screenshot::HEIGHT as f32,
    );
    value
        .to_str()
        .and_then(|s| s.split_once(','))
        .and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?)))
        .filter(|&(x, y)| (0.0..=size.0).contains(&x) && (0.0..=size.1).contains(&y))
        .ok_or_else(|| ArgError::InvalidPick(lossy(&value)))
}

/// Parses `X,Y` tile coordinates. Any integers are accepted; the camera clamps to the map.
pub fn parse_tile(value: &OsString) -> Option<(i32, i32)> {
    let (x, y) = value.to_str()?.split_once(',')?;
    Some((x.parse().ok()?, y.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(s: &str) -> OsString {
        OsString::from(s)
    }

    #[test]
    fn a_value_is_neither_empty_nor_another_option() {
        let mut args = ["a.png", "", "--windowed"].into_iter().map(os);
        assert_eq!(value(&mut args, "--x"), Ok(os("a.png")));
        assert_eq!(value(&mut args, "--x"), Err(ArgError::MissingValue("--x")));
        assert_eq!(value(&mut args, "--x"), Err(ArgError::MissingValue("--x")));
        assert_eq!(value(&mut args, "--x"), Err(ArgError::MissingValue("--x")));
    }

    #[test]
    fn a_tile_names_its_flag_when_invalid() {
        let mut args = ["3,-4", "3"].into_iter().map(os);
        assert_eq!(tile(&mut args, "--center"), Ok((3, -4)));
        assert_eq!(
            tile(&mut args, "--center"),
            Err(ArgError::InvalidTile("--center", "3".into()))
        );
        assert_eq!(parse_tile(&os("1,2,3")), None);
    }

    #[test]
    fn set_once_refuses_a_second_value() {
        let mut slot = None;
        assert_eq!(set_once(&mut slot, 1, "--seed"), Ok(()));
        assert_eq!(
            set_once(&mut slot, 2, "--seed"),
            Err(ArgError::Repeated("--seed"))
        );
    }

    #[test]
    fn seeds_are_decimal_or_hex() {
        assert_eq!(parse_seed(os("42")), Ok(42));
        assert_eq!(parse_seed(os("0xff")), Ok(255));
        assert_eq!(
            parse_seed(os("0xzz")),
            Err(ArgError::InvalidSeed("0xzz".into()))
        );
        assert_eq!(
            parse_seed(os("-1")),
            Err(ArgError::InvalidSeed("-1".into()))
        );
    }

    #[test]
    fn numbers_are_checked_against_their_range() {
        assert_eq!(
            parse_frames(os("0")),
            Err(ArgError::InvalidFrames("0".into()))
        );
        assert_eq!(parse_frames(os("3")), Ok(3));
        assert!(parse_zoom(os(&format!("{MIN_DISTANCE}"))).is_ok());
        assert!(parse_zoom(os(&format!("{}", MAX_DISTANCE + 1.0))).is_err());
        assert!(parse_yaw(os("NaN")).is_err());
        assert_eq!(
            parse_terrain_level(os(&format!("{}", LEVELS - 1))),
            Ok(LEVELS - 1)
        );
        assert!(parse_terrain_level(os(&format!("{LEVELS}"))).is_err());
        assert!(parse_pick(os("0,0")).is_ok());
        assert!(parse_pick(os("-1,0")).is_err());
    }
}
