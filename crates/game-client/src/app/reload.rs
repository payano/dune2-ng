//! Hot reload of the data files (M4-02): saving `units.ron`, `buildings.ron`, `weapons.ron` or
//! `ai.ron` while the game runs puts the new values into play within about half a second.
//!
//! The files' modification times are polled twice a second (four files: cheaper and simpler
//! than a file-watching crate, and the same on every OS). On a change the rules are loaded
//! again and, if they differ, sent as a [`Command::SetRules`]: the world changes only by
//! stepping, like for any other input. The new rules must keep the running game's types
//! ([`Rules::check_change`]); a file that does not load or is refused leaves the game as it is
//! and shows why. `ai.ron` goes straight to the computer players ([`Ai::set_config`]), which
//! the client runs; they keep the difficulty the game was started with. In multiplayer both
//! would have to reach every peer; for now it is a single-player tool.
//!
//! `models.ron` is not reloaded: the model library is built once at startup.
//!
//! [`Rules::check_change`]: game_core::Rules::check_change
//! [`Ai::set_config`]: game_core::Ai::set_config

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use game_core::{Command, Rules, RulesChangeError, World};
use game_data::AiLevels;

use crate::app::ai::AiPlayers;
use crate::sim::{PendingCommands, Sim};

/// The files watched, in the order they are reported.
const FILES: [&str; 4] = [
    game_data::UNITS_FILE,
    game_data::BUILDINGS_FILE,
    game_data::WEAPONS_FILE,
    game_data::AI_FILE,
];
/// Seconds between looks at the files.
const POLL_SECONDS: f32 = 0.5;
/// Seconds a notice stays on screen.
const NOTICE_SECONDS: f32 = 6.0;

/// Watches the shipped data directory while the game is played.
pub struct ReloadPlugin;

impl Plugin for ReloadPlugin {
    fn build(&self, app: &mut App) {
        let Some(dir) = game_data::find_data_dir() else {
            warn!("no data directory: data files will not be reloaded");
            return;
        };
        app.insert_resource(DataWatch::new(dir))
            .init_resource::<ReloadNotice>()
            .add_systems(Update, watch)
            .add_systems(EguiPrimaryContextPass, show_notice);
    }
}

/// The data directory and the files' modification times when last looked at.
#[derive(Resource, Debug)]
pub struct DataWatch {
    dir: PathBuf,
    stamps: [Option<SystemTime>; FILES.len()],
    /// Real time of the next look, in seconds.
    next_poll: f32,
}

impl DataWatch {
    pub fn new(dir: PathBuf) -> DataWatch {
        let stamps = stamps(&dir);
        DataWatch {
            dir,
            stamps,
            next_poll: 0.0,
        }
    }

    /// The files changed (or gone, or back) since the last call, in [`FILES`] order.
    fn changed(&mut self) -> Vec<&'static str> {
        let now = stamps(&self.dir);
        let changed = FILES
            .iter()
            .zip(self.stamps.iter().zip(&now))
            .filter(|(_, (old, new))| old != new)
            .map(|(&name, _)| name)
            .collect();
        self.stamps = now;
        changed
    }
}

fn stamps(dir: &Path) -> [Option<SystemTime>; FILES.len()] {
    FILES.map(|name| {
        std::fs::metadata(dir.join(name))
            .and_then(|m| m.modified())
            .ok()
    })
}

/// What the data files hold now, measured against the running game.
#[derive(Debug)]
pub struct Reload {
    /// New rules for the world; `None` if they equal the rules in force.
    pub rules: Option<Rules>,
    /// How the AI plays at each level, for the new rules.
    pub ai: AiLevels,
}

/// Why the data files cannot be put into play.
#[derive(Debug)]
pub enum ReloadError {
    /// A file does not load.
    Data(game_data::DataError),
    /// The rules load, but the running game cannot take them ([`Rules::check_change`]).
    Refused(RulesChangeError),
}

impl std::fmt::Display for ReloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReloadError::Data(error) => write!(f, "{error}"),
            ReloadError::Refused(error) => write!(f, "not applied: {error}"),
        }
    }
}

impl std::error::Error for ReloadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ReloadError::Data(error) => Some(error),
            ReloadError::Refused(error) => Some(error),
        }
    }
}

/// Loads the data files in `dir` and checks them against `world`.
///
/// # Errors
/// Why the files cannot be used: one that does not load, or rules the running game cannot
/// take ([`Rules::check_change`]).
pub fn load(dir: &Path, world: &World) -> Result<Reload, ReloadError> {
    let rules = game_data::load_rules(dir).map_err(ReloadError::Data)?;
    world
        .rules()
        .check_change(&rules)
        .map_err(ReloadError::Refused)?;
    let ai = game_data::load_ai(dir, &rules).map_err(ReloadError::Data)?;
    let rules = (rules != *world.rules()).then_some(rules);
    Ok(Reload { rules, ai })
}

/// The last reload's outcome, shown for [`NOTICE_SECONDS`].
#[derive(Resource, Debug, Default)]
pub struct ReloadNotice {
    pub text: String,
    pub error: bool,
    /// Real time it was set, in seconds.
    pub since: f32,
}

fn watch(
    time: Res<Time<Real>>,
    mut watch: ResMut<DataWatch>,
    sim: Res<Sim>,
    ais: Option<ResMut<AiPlayers>>,
    mut pending: ResMut<PendingCommands>,
    mut notice: ResMut<ReloadNotice>,
) {
    let now = time.elapsed_secs();
    if now < watch.next_poll {
        return;
    }
    watch.next_poll = now + POLL_SECONDS;
    let changed = watch.changed();
    if changed.is_empty() {
        return;
    }
    let (text, error) = match load(&watch.dir, sim.world()) {
        Ok(reload) => (apply(reload, ais, &mut pending, &changed), false),
        Err(why) => (format!("{}: {why}", changed.join(", ")), true),
    };
    if error {
        warn!("data reload: {text}");
    } else {
        info!("data reload: {text}");
    }
    *notice = ReloadNotice {
        text,
        error,
        since: now,
    };
}

/// Puts `reload` into play: the rules as the next tick's first command, the AI's settings
/// into every computer player. Returns the notice.
fn apply(
    reload: Reload,
    ais: Option<ResMut<AiPlayers>>,
    pending: &mut PendingCommands,
    changed: &[&str],
) -> String {
    let mut what = Vec::new();
    if let Some(rules) = reload.rules {
        pending.0.insert(0, Command::SetRules(Box::new(rules)));
        what.push("rules");
    }
    if let Some(mut ais) = ais
        && ais.set_levels(&reload.ai)
    {
        what.push("AI");
    }
    let files = changed.join(", ");
    if what.is_empty() {
        format!("{files}: reloaded, nothing changed")
    } else {
        format!("{files}: reloaded, {} updated", what.join(" and "))
    }
}

fn show_notice(
    mut contexts: EguiContexts,
    time: Res<Time<Real>>,
    notice: Res<ReloadNotice>,
) -> Result {
    if notice.text.is_empty() || time.elapsed_secs() - notice.since > NOTICE_SECONDS {
        return Ok(());
    }
    let color = if notice.error {
        egui::Color32::from_rgb(255, 120, 90)
    } else {
        egui::Color32::from_rgb(150, 230, 140)
    };
    egui::Area::new(egui::Id::new("reload notice"))
        .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 48.0))
        .interactable(false)
        .show(contexts.ctx_mut()?, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.colored_label(color, &notice.text);
            });
        });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use game_core::Map;
    use game_data::Difficulty;

    /// A copy of the shipped data files in a fresh directory.
    fn data_copy(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("reload-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let shipped = game_data::find_data_dir().expect("shipped data");
        for file in FILES {
            std::fs::copy(shipped.join(file), dir.join(file)).expect("copy");
        }
        dir
    }

    fn world() -> World {
        let rules = game_data::load_shipped_rules().expect("shipped data");
        World::new(rules, Map::new(8, 8), 1)
    }

    /// Changes the unit type `name` in `units.ron` in `dir` as `change` says, the rest of the
    /// file kept as it is ([`game_data::ron_edit::patch`]), so the test does not depend on
    /// how the shipped file is laid out.
    fn edit_unit(dir: &Path, name: &str, change: impl FnOnce(&mut game_data::UnitDef)) {
        let path = dir.join(game_data::UNITS_FILE);
        let text = std::fs::read_to_string(&path).expect("readable");
        let mut file = game_data::parse_units(&text).expect("shipped units parse");
        let unit = (file.units.iter_mut())
            .find(|unit| unit.name == name)
            .unwrap_or_else(|| panic!("no unit `{name}`"));
        change(unit);
        let patched = game_data::ron_edit::patch(&text, &file).expect("patches");
        std::fs::write(&path, patched).expect("writable");
    }

    #[test]
    fn unchanged_files_give_no_new_rules() {
        let dir = data_copy("same");
        let reload = load(&dir, &world()).expect("loads");
        assert!(reload.rules.is_none());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn an_edited_units_file_reaches_the_running_world() {
        let dir = data_copy("units");
        let mut world = world();
        let tank = world.rules().unit_kind("tank").expect("a tank");
        let old = world.rules().unit(tank).expect("tank").health;
        edit_unit(&dir, "tank", |tank| tank.health = old + 1);

        let reload = load(&dir, &world).expect("loads");
        let rules = reload.rules.expect("new rules");
        world.step(&[Command::SetRules(Box::new(rules))]);
        assert_eq!(world.rules().unit(tank).expect("tank").health, old + 1);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_broken_or_refused_file_says_why() {
        let dir = data_copy("broken");
        let world = world();
        // Text after the file's value: not RON, however the file is laid out.
        let path = dir.join(game_data::UNITS_FILE);
        let text = std::fs::read_to_string(&path).expect("readable");
        std::fs::write(&path, text + "\n(oops").expect("writable");
        let why = load(&dir, &world).expect_err("does not parse").to_string();
        assert!(why.contains(game_data::UNITS_FILE), "{why}");
        std::fs::remove_dir_all(dir).ok();

        let dir = data_copy("refused");
        edit_unit(&dir, "tank", |tank| tank.name = "heavy_tank".into());
        let why = load(&dir, &world).expect_err("a renamed type");
        assert!(matches!(why, ReloadError::Refused(_)), "{why}");
        let cause = std::error::Error::source(&why).expect("the refusal is the cause");
        assert!(cause.is::<RulesChangeError>(), "{cause}");
        let why = why.to_string();
        assert!(
            why.starts_with("not applied: the unit types changed"),
            "{why}"
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn the_watch_sees_a_saved_file() {
        let dir = data_copy("watch");
        let mut watch = DataWatch::new(dir.clone());
        assert!(watch.changed().is_empty());
        let path = dir.join(game_data::WEAPONS_FILE);
        let later = SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options()
            .append(true)
            .open(&path)
            .and_then(|f| f.set_modified(later))
            .expect("touch");
        assert_eq!(watch.changed(), [game_data::WEAPONS_FILE]);
        assert!(watch.changed().is_empty());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_changed_ai_file_reaches_the_computer_players() {
        use bevy::ecs::system::RunSystemOnce;
        let dir = data_copy("ai");
        let world = world();
        let rules = world.rules().clone();
        let shipped = game_data::load_ai(&dir, &rules).expect("ai loads");
        let path = dir.join(game_data::AI_FILE);
        let text = std::fs::read_to_string(&path).expect("readable");
        let mut file = game_data::parse_ai(&text).expect("shipped ai parses");
        file.medium.think_interval = "0.35".parse().expect("a decimal");
        let patched = game_data::ron_edit::patch(&text, &file).expect("patches");
        std::fs::write(&path, patched).expect("writable");
        let reload = load(&dir, &world).expect("loads");
        assert_eq!(reload.ai.medium.think_interval, 7);

        let mut app = App::new();
        app.insert_resource(AiPlayers::for_opponents(&shipped, Difficulty::Medium))
            .init_resource::<PendingCommands>();
        let text = app
            .world_mut()
            .run_system_once(
                move |ais: Option<ResMut<AiPlayers>>, mut pending: ResMut<PendingCommands>| {
                    apply(
                        Reload {
                            rules: None,
                            ai: reload.ai.clone(),
                        },
                        ais,
                        &mut pending,
                        &[game_data::AI_FILE],
                    )
                },
            )
            .expect("runs");
        assert_eq!(text, "ai.ron: reloaded, AI updated");
        let ais = app.world().resource::<AiPlayers>();
        assert!(ais.ais.iter().all(|ai| ai.config().think_interval == 7));
        assert!(app.world().resource::<PendingCommands>().0.is_empty());
        std::fs::remove_dir_all(dir).ok();
    }
}
