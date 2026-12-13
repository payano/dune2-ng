//! The computer players' settings: `ai.ron` converted against the rules ([`to_ai`]).

use std::path::Path;

use game_core::{AiConfig, Rules, TargetWorth};

use crate::ticks::seconds_to_ticks;
use crate::{AI_FILE, AiFile, DataError, find_data_dir, parse_ai};

/// Converts `ai.ron` into an [`AiConfig`] for `rules`: the think interval from seconds to
/// ticks (rounded down), building names to kinds.
///
/// # Errors
/// An interval under one tick, a negative distance or target cost, or an unknown or unproducible building
/// name.
pub fn to_ai(file: &AiFile, rules: &Rules) -> Result<AiConfig, DataError> {
    let value = |message: String| DataError::Value {
        file: AI_FILE.into(),
        message,
    };
    let think_interval = seconds_to_ticks(file.think_interval).ok_or_else(|| {
        value(format!(
            "think_interval {} is under one tick",
            file.think_interval
        ))
    })?;
    let kinds = |field: &str, names: &[String]| -> Result<Vec<_>, DataError> {
        (names.iter())
            .map(|name| {
                rules
                    .building_kind(name)
                    .filter(|&k| rules.building(k).is_some_and(|t| t.recipe.is_some()))
                    .ok_or_else(|| {
                        value(format!(
                            "{field}: '{name}' is no building type with a recipe"
                        ))
                    })
            })
            .collect()
    };
    let t = &file.targets;
    let distances = [
        file.muster_radius,
        file.wave_spread,
        file.fight_radius,
        file.defence_radius,
        file.harvester_defence_radius,
        file.rally_distance,
        file.high_ground_search,
    ];
    if distances.iter().any(|&d| d < 0) {
        return Err(value("distances must not be negative".into()));
    }
    if t.per_tile < 0 || t.defence_percent < 0 {
        return Err(value(
            "targets: per_tile and defence_percent must not be negative".into(),
        ));
    }
    Ok(AiConfig {
        think_interval,
        build_order: kinds("build_order", &file.build_order)?,
        expand_order: kinds("expand_order", &file.expand_order)?,
        expand_credits: file.expand_credits,
        harvesters_per_refinery: file.harvesters_per_refinery,
        first_wave: file.first_wave,
        wave_growth: file.wave_growth,
        max_wave: file.max_wave,
        muster_radius: file.muster_radius,
        wave_spread: file.wave_spread,
        retreat_percent: file.retreat_percent,
        fight_radius: file.fight_radius,
        targets: TargetWorth {
            harvester: t.harvester,
            refinery: t.refinery,
            factory: t.factory,
            builder: t.builder,
            turret: t.turret,
            other: t.other,
            per_tile: t.per_tile,
            defence_percent: t.defence_percent,
        },
        defence_radius: file.defence_radius,
        harvester_defence_radius: file.harvester_defence_radius,
        engage_percent: file.engage_percent,
        scouts: file.scouts,
        scout_guard: file.scout_guard,
        rally_distance: file.rally_distance,
        high_ground_search: file.high_ground_search,
    })
}

/// Loads `ai.ron` from `dir` for `rules`.
///
/// # Errors
/// A file that cannot be read, parsed or converted ([`to_ai`]).
pub fn load_ai(dir: &Path, rules: &Rules) -> Result<AiConfig, DataError> {
    let path = dir.join(AI_FILE);
    let text = std::fs::read_to_string(&path).map_err(|error| DataError::Io { path, error })?;
    to_ai(&parse_ai(&text)?, rules)
}

/// Loads the shipped `ai.ron` ([`find_data_dir`], [`load_ai`]).
///
/// # Errors
/// No data directory, or see [`load_ai`].
pub fn load_shipped_ai(rules: &Rules) -> Result<AiConfig, DataError> {
    load_ai(&find_data_dir().ok_or(DataError::NoDataDir)?, rules)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_dir::read_shipped as read;
    use crate::load_shipped_rules;

    #[test]
    fn the_shipped_ai_loads() {
        let rules = load_shipped_rules().unwrap_or_else(|e| panic!("{e}"));
        let ai = load_shipped_ai(&rules).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(ai.think_interval, 10);
        assert!(!ai.build_order.is_empty());
    }

    #[test]
    fn ai_names_must_be_buildable() {
        let rules = load_shipped_rules().expect("shipped");
        let mut file = parse_ai(&read(AI_FILE)).expect("parses");
        file.build_order.push("construction_yard".into());
        assert!(matches!(to_ai(&file, &rules), Err(DataError::Value { .. })));
        file.build_order.pop();
        file.think_interval = "0.01".parse().expect("decimal");
        assert!(matches!(to_ai(&file, &rules), Err(DataError::Value { .. })));
    }
}
