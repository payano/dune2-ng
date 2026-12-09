//! The value parsers: the value after a flag ([`value`], [`path`], [`tile`]), a flag given
//! once ([`set_once`]) and the values themselves (seeds, frames, distances, pixels, tiles).
//! Shared with the editor program, which parses its own, smaller command line.

use std::ffi::OsString;
use std::path::PathBuf;

use super::ArgError;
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

pub(super) fn lossy(value: &OsString) -> String {
    value.to_string_lossy().into_owned()
}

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

pub fn parse_zoom(value: OsString) -> Result<f32, ArgError> {
    value
        .to_str()
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|d| (MIN_DISTANCE..=MAX_DISTANCE).contains(d))
        .ok_or_else(|| ArgError::InvalidZoom(lossy(&value)))
}

pub(super) fn parse_yaw(value: OsString) -> Result<f32, ArgError> {
    value
        .to_str()
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|a| a.is_finite())
        .ok_or_else(|| ArgError::InvalidYaw(lossy(&value)))
}

pub(super) fn parse_terrain_level(value: OsString) -> Result<usize, ArgError> {
    value
        .to_str()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&level| level < LEVELS)
        .ok_or_else(|| ArgError::InvalidTerrainLevel(lossy(&value)))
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
