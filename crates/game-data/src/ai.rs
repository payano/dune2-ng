//! The computer players' settings: `ai.ron` converted against the rules ([`to_ai`]).

use std::path::Path;

use game_core::{AiConfig, BaseLevel, BuildStep, Rules, TargetWorth};

use crate::ticks::seconds_to_ticks;
use crate::{
    AI_FILE, AiDef, AiFile, ByDifficulty, DataEntry, DataError, Difficulty, ValueProblem,
    find_data_dir, parse_ai,
};

/// How computer players of each level play, checked against the rules.
pub type AiLevels = ByDifficulty<AiConfig>;

/// Converts `ai.ron` for `rules`: every level, so a mistake in one shows whichever is played.
///
/// # Errors
/// What is wrong with a level ([`to_ai_config`]), naming it.
pub fn to_ai(file: &AiFile, rules: &Rules) -> Result<AiLevels, DataError> {
    let level = |difficulty: Difficulty| {
        to_ai_config(file.get(difficulty), rules).map_err(|problem| DataError::Value {
            entry: DataEntry::Ai(difficulty),
            problem,
        })
    };
    Ok(AiLevels {
        easy: level(Difficulty::Easy)?,
        medium: level(Difficulty::Medium)?,
        hard: level(Difficulty::Hard)?,
    })
}

/// Converts the settings of one computer player into an [`AiConfig`] for `rules`: the think
/// interval from seconds to ticks (rounded down), building names to kinds, and
/// `base_level_<N>` in the build and expand orders to a [`BuildStep::BaseLevel`].
///
/// # Errors
/// An interval under one tick, a negative distance or target cost, an unknown or unproducible
/// building name, or a base level the rules do not raise a base to.
pub fn to_ai_config(def: &AiDef, rules: &Rules) -> Result<AiConfig, ValueProblem> {
    let think_interval = seconds_to_ticks(def.think_interval).ok_or(ValueProblem::OutOfRange {
        field: "think_interval",
        value: def.think_interval,
    })?;
    let step = |field: &'static str, name: &String| match level_step(name) {
        Some(level) if (BaseLevel(2)..=rules.top_base_level()).contains(&level) => {
            Ok(BuildStep::BaseLevel(level))
        }
        Some(_) => Err(ValueProblem::NoSuchLevel {
            field,
            name: name.clone(),
            top: rules.top_base_level(),
        }),
        None => (rules.building_kind(name))
            .filter(|&k| rules.building(k).is_some_and(|t| t.recipe.is_some()))
            .map(BuildStep::Building)
            .ok_or_else(|| ValueProblem::NotBuildable {
                field,
                name: name.clone(),
            }),
    };
    let steps = |field, names: &[String]| {
        (names.iter())
            .map(|name| step(field, name))
            .collect::<Result<Vec<_>, _>>()
    };
    let build_order = steps("build_order", &def.build_order)?;
    let expand_order = steps("expand_order", &def.expand_order)?;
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
        return Err(ValueProblem::Negative("distances"));
    }
    if t.per_tile < 0 || t.defence_percent < 0 {
        return Err(ValueProblem::Negative(
            "targets: per_tile and defence_percent",
        ));
    }
    Ok(AiConfig {
        think_interval,
        build_order,
        expand_order,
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

/// The name a build order gives the upgrade of a base to a level: `base_level_<level>`.
const BASE_LEVEL_PREFIX: &str = "base_level_";

/// The base level a build or expand order step of `ai.ron` names (`base_level_2`), if it
/// names one rather than a building.
#[must_use]
pub fn level_step(name: &str) -> Option<BaseLevel> {
    name.strip_prefix(BASE_LEVEL_PREFIX)?
        .parse()
        .ok()
        .map(BaseLevel)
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

    /// The level and the problem `file` is refused for.
    fn problem(file: &AiFile, rules: &Rules) -> (Difficulty, ValueProblem) {
        match to_ai(file, rules) {
            Err(DataError::Value {
                entry: DataEntry::Ai(level),
                problem,
            }) => (level, problem),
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
            def.build_order.push("no_such_building".into());
            let expected = ValueProblem::NotBuildable {
                field: "build_order",
                name: "no_such_building".into(),
            };
            assert_eq!(problem(&file, &rules), (level, expected));
        }
        let mut file = shipped;
        file.easy.think_interval = "0.01".parse().expect("decimal");
        assert!(matches!(
            problem(&file, &rules),
            (
                Difficulty::Easy,
                ValueProblem::OutOfRange {
                    field: "think_interval",
                    ..
                }
            )
        ));
    }

    #[test]
    fn the_build_order_names_base_levels() {
        let rules = load_shipped_rules().expect("shipped");
        let mut def = parse_ai(&read(AI_FILE)).expect("parses").hard;
        def.build_order = vec!["refinery".into(), "base_level_3".into()];
        let config = to_ai_config(&def, &rules).expect("fits");
        let refinery = rules.building_kind("refinery").expect("shipped");
        assert_eq!(
            config.build_order,
            [
                BuildStep::Building(refinery),
                BuildStep::BaseLevel(BaseLevel(3))
            ]
        );
        for wrong in ["base_level_1", "base_level_4"] {
            def.build_order = vec![wrong.into()];
            let problem = to_ai_config(&def, &rules).expect_err(wrong);
            assert!(matches!(problem, ValueProblem::NoSuchLevel { name, .. } if name == wrong));
        }
        def.build_order = vec!["base_level_x".into()];
        assert!(matches!(
            to_ai_config(&def, &rules),
            Err(ValueProblem::NotBuildable { .. })
        ));
    }

    #[test]
    fn a_file_without_one_of_the_levels_is_refused() {
        let text = read(AI_FILE).replace("    medium: (", "    middling: (");
        assert!(matches!(parse_ai(&text), Err(DataError::Parse { .. })));
    }
}
