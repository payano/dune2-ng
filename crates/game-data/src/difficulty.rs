//! How strong a computer player is ([`Difficulty`]), and a value for each level
//! ([`ByDifficulty`]).

use std::fmt;

use serde::{Deserialize, Serialize};

/// How strong a computer player is. The levels differ only in how it plays (`ai.ron`): none
/// gets free credits or sees through the fog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Difficulty {
    Easy,
    #[default]
    Medium,
    /// As well as the computer player can.
    Hard,
}

impl Difficulty {
    /// Every level, weakest first.
    pub const ALL: [Difficulty; 3] = [Difficulty::Easy, Difficulty::Medium, Difficulty::Hard];

    /// The level's name, as in `ai.ron` and on the command line.
    pub const fn name(self) -> &'static str {
        match self {
            Difficulty::Easy => "easy",
            Difficulty::Medium => "medium",
            Difficulty::Hard => "hard",
        }
    }

    /// The level called `name`, if there is one.
    pub fn from_name(name: &str) -> Option<Difficulty> {
        Difficulty::ALL.into_iter().find(|d| d.name() == name)
    }
}

impl fmt::Display for Difficulty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// One `T` per [`Difficulty`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ByDifficulty<T> {
    pub easy: T,
    pub medium: T,
    pub hard: T,
}

impl<T> ByDifficulty<T> {
    /// The value for `difficulty`.
    pub const fn get(&self, difficulty: Difficulty) -> &T {
        match difficulty {
            Difficulty::Easy => &self.easy,
            Difficulty::Medium => &self.medium,
            Difficulty::Hard => &self.hard,
        }
    }

    /// The values, weakest level first.
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        [&self.easy, &self.medium, &self.hard].into_iter()
    }

    /// The values to change, weakest level first.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut T> {
        [&mut self.easy, &mut self.medium, &mut self.hard].into_iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_level_is_found_by_its_name_only() {
        for level in Difficulty::ALL {
            assert_eq!(Difficulty::from_name(level.name()), Some(level));
        }
        assert_eq!(Difficulty::from_name("Hard"), None);
        assert_eq!(Difficulty::from_name(""), None);
        assert_eq!(Difficulty::default(), Difficulty::Medium);
    }

    #[test]
    fn values_go_with_their_level() {
        let mut names = ByDifficulty {
            easy: "easy".to_owned(),
            medium: "medium".to_owned(),
            hard: "hard".to_owned(),
        };
        assert!(
            Difficulty::ALL
                .iter()
                .all(|&d| names.get(d).as_str() == d.name())
        );
        assert!(
            names
                .iter()
                .zip(Difficulty::ALL)
                .all(|(n, d)| n == d.name())
        );
        names.iter_mut().for_each(|n| n.push('!'));
        assert_eq!(names.get(Difficulty::Hard), "hard!");
    }
}
