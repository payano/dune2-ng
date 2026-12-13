//! The computer players' settings: `ai.ron` converted against the rules ([`to_ai`]).

use std::path::Path;

use game_core::{AiConfig, Rules, TargetWorth};

use crate::ticks::seconds_to_ticks;
use crate::{AI_FILE, AiDef, AiFile, ByDifficulty, DataError, Difficulty, find_data_dir, parse_ai};

/// How computer players of each level play, checked against the rules.
pub type AiLevels = ByDifficulty<AiConfig>;

/// Converts `ai.ron` for `rules`: every level, so a mistake in one shows whichever is played.
///
/// # Errors
/// What is wrong with a level ([`to_ai_config`]), naming it.
pub fn to_ai(file: &AiFile, rules: &Rules) -> Result<AiLevels, DataError> {
    let level = |difficulty: Difficulty| {
        to_ai_config(file.get(difficulty), rules).map_err(|error| match error {
            DataError::Value { file, message } => DataError::Value {
                file,
                message: format!("{difficulty}: {message}"),
            },
            other => other,
        })
    };
    Ok(AiLevels {
        easy: level(Difficulty::Easy)?,
        medium: level(Difficulty::Medium)?,
        hard: level(Difficulty::Hard)?,
    })
}

/// Converts the settings of one computer player into an [`AiConfig`] for `rules`: the think
/// interval from seconds to ticks (rounded down), building names to kinds.
///
/// # Errors
/// An interval under one tick, a negative distance or target cost, or an unknown or unproducible building
/// name.
pub fn to_ai_config(def: &AiDef, rules: &Rules) -> Result<AiConfig, DataError> {
    let value = |message: String| DataError::Value {
        file: AI_FILE.into(),
        message,
    };
    let think_interval = seconds_to_ticks(def.think_interval).ok_or_else(|| {
        value(format!(
            "think_interval {} is under one tick",
            def.think_interval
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
    let t = &def.targets;
    let distances = [
        def.muster_radius,
        def.wave_spread,
        def.fight_radius,
        def.defence_radius,
        def.harvester_defence_radius,
        def.rally_distance,
        def.high_ground_search,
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
        build_order: kinds("build_order", &def.build_order)?,
        expand_order: kinds("expand_order", &def.expand_order)?,
        expand_credits: def.expand_credits,
        harvesters_per_refinery: def.harvesters_per_refinery,
        first_wave: def.first_wave,
        wave_growth: def.wave_growth,
        max_wave: def.max_wave,
        muster_radius: def.muster_radius,
        wave_spread: def.wave_spread,
        retreat_percent: def.retreat_percent,
        fight_radius: def.fight_radius,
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
        defence_radius: def.defence_radius,
        harvester_defence_radius: def.harvester_defence_radius,
        engage_percent: def.engage_percent,
        scouts: def.scouts,
        scout_guard: def.scout_guard,
        rally_distance: def.rally_distance,
        high_ground_search: def.high_ground_search,
    })
}

/// Loads `ai.ron` from `dir` for `rules`.
///
/// # Errors
/// A file that cannot be read, parsed or converted ([`to_ai`]).
pub fn load_ai(dir: &Path, rules: &Rules) -> Result<AiLevels, DataError> {
    let path = dir.join(AI_FILE);
    let text = std::fs::read_to_string(&path).map_err(|error| DataError::Io { path, error })?;
    to_ai(&parse_ai(&text)?, rules)
}

/// Loads the shipped `ai.ron` ([`find_data_dir`], [`load_ai`]).
///
/// # Errors
/// No data directory, or see [`load_ai`].
pub fn load_shipped_ai(rules: &Rules) -> Result<AiLevels, DataError> {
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
        assert!(ai.iter().all(|level| !level.build_order.is_empty()));
        assert!(ai.easy.think_interval > ai.hard.think_interval);
    }

    /// The message of the error `file` gives.
    fn problem(file: &AiFile, rules: &Rules) -> String {
        match to_ai(file, rules) {
            Err(DataError::Value { message, .. }) => message,
            other => panic!("expected a value error, got {other:?}"),
        }
    }

    #[test]
    fn every_level_is_checked_and_named() {
        let rules = load_shipped_rules().expect("shipped");
        let shipped = parse_ai(&read(AI_FILE)).expect("parses");
        for level in Difficulty::ALL {
            let mut file = shipped.clone();
            let def = (file.iter_mut().zip(Difficulty::ALL))
                .find_map(|(def, d)| (d == level).then_some(def))
                .expect("every level has settings");
            def.build_order.push("construction_yard".into());
            let message = problem(&file, &rules);
            assert!(message.starts_with(level.name()), "{message}");
        }
        let mut file = shipped;
        file.easy.think_interval = "0.01".parse().expect("decimal");
        assert!(problem(&file, &rules).starts_with("easy: think_interval"));
    }

    #[test]
    fn a_file_without_one_of_the_levels_is_refused() {
        let text = read(AI_FILE).replace("    medium: (", "    middling: (");
        assert!(matches!(parse_ai(&text), Err(DataError::Parse { .. })));
    }
}
