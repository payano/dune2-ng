//! The unit designer (X-17): the game's unit, building and weapon types as lists with a form
//! per entry, checked live the way the game loads them, and saved into the data files with
//! their comments kept ([`doc`]). A running game picks saved changes up by itself (hot reload,
//! M4-02); new, renamed or removed types need a new game. A name typed into a form renames
//! the entry when the field is left (Enter, or a click elsewhere), and with it everything that
//! names it (X-18). The Units tab also shows the selected unit's model on a turntable, with a
//! form for its recipe in `models.ron` (X-19, [`model_form`], [`preview`]), and the test fight:
//! N of the selected unit against N of another, run by the sim and shown live in a view of its
//! own (X-20, [`fight`], [`fight_view`]).
//!
//! It is a view of `game-editor` beside the map editor ([`EditorView`]): its panels cover the
//! window while it is shown.

pub mod doc;
pub mod doc_error;
mod fight;
mod fight_view;
mod model_form;
mod preview;

use std::collections::BTreeMap;

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use game_data::{BuildDef, BuildingDef, Decimal, HarvesterDef, UnitDef, WeaponDef};

use doc::{DataDoc, Table};
use doc_error::LoadError;
use fight_view::FightView;
use preview::Preview;

/// A message for the status line: its text and whether it is good news.
type Status = Option<(String, bool)>;

/// Which view of the editor program shows.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditorView {
    #[default]
    Map,
    Designer,
    /// The designer's test fight, in the 3D view.
    Fight,
}

/// The designer's state.
#[derive(Resource)]
pub struct Designer {
    /// The files, or why they could not be read.
    doc: Result<DataDoc, LoadError>,
    table: Table,
    /// The selected entry of each table.
    selected: [usize; Table::ALL.len()],
    /// The last save's outcome.
    status: Status,
}

impl Designer {
    /// Reads the shipped data files.
    pub fn load() -> Designer {
        let doc = game_data::find_data_dir()
            .ok_or(LoadError::NoDataDir)
            .and_then(|dir| DataDoc::load(&dir));
        Designer {
            doc,
            table: Table::Units,
            selected: [0; Table::ALL.len()],
            status: None,
        }
    }
}

/// The view switch and the designer.
pub struct DesignerPlugin;

impl Plugin for DesignerPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<EditorView>()
            .insert_resource(Designer::load())
            .add_plugins(fight_view::plugin)
            .add_systems(
                Startup,
                (
                    preview::setup,
                    fight_at_start.run_if(resource_exists::<FightAtStart>),
                ),
            )
            .add_systems(Update, (preview::rebuild, preview::turn).chain())
            .add_systems(
                EguiPrimaryContextPass,
                (
                    view_bar,
                    preview::register,
                    panel.run_if(resource_equals(EditorView::Designer)),
                    fight_view::window.run_if(resource_equals(EditorView::Fight)),
                )
                    .chain(),
            );
    }
}

/// `--fight`: start with a test fight of the first unit type against itself, as
/// [`fight_form`] would.
#[derive(Resource)]
pub struct FightAtStart;

fn fight_at_start(designer: Res<Designer>, mut fight: ResMut<FightView>) {
    let Ok(doc) = &designer.doc else {
        return;
    };
    let units = doc.names(Table::Units);
    let (Ok(rules), Ok(recipes), Some(first)) = (doc.check(), doc.recipes(), units.first()) else {
        warn!("--fight: the data files do not pass the check");
        return;
    };
    fight.opponent = first.clone();
    fight.start(rules, recipes, first);
}

/// The switch between the map editor and the designer, at the top right of both.
pub fn view_bar(mut contexts: EguiContexts, mut view: ResMut<EditorView>) -> Result {
    egui::Area::new(egui::Id::new("view switch"))
        .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-8.0, 6.0))
        .order(egui::Order::Foreground)
        .show(contexts.ctx_mut()?, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let views = [
                        (EditorView::Map, "Map editor"),
                        (EditorView::Designer, "Unit designer"),
                        (EditorView::Fight, "Test fight"),
                    ];
                    // The fight is started from the designer, and shown only while it runs.
                    let shown = if *view == EditorView::Fight { 3 } else { 2 };
                    for (v, label) in views.into_iter().take(shown) {
                        if ui.selectable_label(*view == v, label).clicked() {
                            *view = v;
                        }
                    }
                });
            });
        });
    Ok(())
}

fn panel(
    mut contexts: EguiContexts,
    mut designer: ResMut<Designer>,
    mut preview: ResMut<Preview>,
    mut fight: ResMut<FightView>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    let mut root = egui::Ui::new(
        ctx.clone(),
        "designer".into(),
        egui::UiBuilder::new()
            .layer_id(egui::LayerId::background())
            .max_rect(ctx.viewport_rect()),
    );
    let root = &mut root;
    let Designer {
        doc,
        table,
        selected,
        status,
    } = &mut *designer;
    let doc = match doc {
        Ok(doc) => doc,
        Err(why) => {
            let why = why.to_string();
            egui::CentralPanel::default().show(root, |ui| {
                ui.colored_label(BAD, format!("cannot read the data files: {why}"));
            });
            return Ok(());
        }
    };
    let check = doc.check();
    let problem = check
        .as_ref()
        .err()
        .and_then(|why| doc.entry_in(why, *table));

    egui::Panel::top("designer bar").show(root, |ui| {
        ui.horizontal(|ui| {
            let save = ui.add_enabled(doc.dirty() && check.is_ok(), egui::Button::new("Save"));
            if save.clicked() {
                *status = Some(match doc.save() {
                    Ok(()) => (
                        "saved: a running game takes the new values now".to_owned(),
                        true,
                    ),
                    Err(why) => (format!("not saved: {why}"), false),
                });
            }
            if ui
                .add_enabled(doc.dirty(), egui::Button::new("Revert"))
                .clicked()
            {
                doc.revert();
                *status = None;
            }
            match &check {
                Ok(_) if doc.dirty() => ui.colored_label(GOOD, "valid, not saved"),
                Ok(_) => ui.colored_label(GOOD, "valid, saved"),
                Err(why) => ui.colored_label(BAD, why.to_string()),
            };
        });
        if let Some((text, ok)) = &*status {
            ui.colored_label(if *ok { GOOD } else { BAD }, text);
        }
    });

    egui::Panel::left("designer list")
        .resizable(false)
        .exact_size(220.0)
        .show(root, |ui| {
            ui.horizontal_wrapped(|ui| {
                for t in Table::ALL {
                    if ui.selectable_label(*table == t, t.label()).clicked() {
                        *table = t;
                    }
                }
            });
            ui.separator();
            let names = doc.names(*table);
            let mut pick = None;
            egui::ScrollArea::vertical()
                .max_height(ui.available_height() - 40.0)
                .show(ui, |ui| {
                    for (i, name) in names.iter().enumerate() {
                        let text = if problem == Some(i) {
                            egui::RichText::new(name).color(BAD)
                        } else {
                            egui::RichText::new(name)
                        };
                        if ui
                            .selectable_label(selected[*table as usize] == i, text)
                            .clicked()
                        {
                            pick = Some(i);
                        }
                    }
                });
            if let Some(i) = pick {
                selected[*table as usize] = i;
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("New").clicked() {
                    let i = doc.add(*table, None);
                    selected[*table as usize] = i;
                }
                if ui
                    .add_enabled(!names.is_empty(), egui::Button::new("Duplicate"))
                    .clicked()
                {
                    let i = doc.add(*table, Some(selected[*table as usize]));
                    selected[*table as usize] = i;
                }
                if ui
                    .add_enabled(!names.is_empty(), egui::Button::new("Delete"))
                    .clicked()
                {
                    *status = match doc.remove(*table, selected[*table as usize]) {
                        Ok(()) => None,
                        Err(why) => Some((format!("not deleted: {why}"), false)),
                    };
                    let left = doc.names(*table).len();
                    selected[*table as usize] =
                        selected[*table as usize].min(left.saturating_sub(1));
                }
            });
        });

    if *table == Table::Units
        && let Some(unit) = doc.units.units.get(selected[*table as usize])
    {
        let unit = unit.name.clone();
        egui::Panel::right("designer model")
            .resizable(false)
            .exact_size(430.0)
            .show(root, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("model scroll")
                    .show(ui, |ui| {
                        fight_form(ui, doc, &unit, check.as_ref().ok(), &mut fight, status);
                        ui.separator();
                        model_form::model_panel(ui, doc, &unit, &mut preview, status);
                    });
            });
    }

    egui::CentralPanel::default().show(root, |ui| {
        egui::ScrollArea::vertical().show(ui, |ui| {
            let i = selected[*table as usize];
            let lists = Lists::of(doc);
            let rename = match *table {
                Table::Units => {
                    (doc.units.units.get_mut(i)).and_then(|unit| unit_form(ui, unit, &lists))
                }
                Table::Buildings => (doc.buildings.buildings.get_mut(i))
                    .and_then(|building| building_form(ui, building, &lists)),
                Table::Weapons => (doc.weapons.weapons.get_mut(i))
                    .and_then(|weapon| weapon_form(ui, weapon, &lists)),
                Table::Armours => {
                    (doc.weapons.armours.get(i)).and_then(|armour| armour_form(ui, armour, &lists))
                }
            };
            if let Some(Rename { table, from, to }) = rename
                && let Some(i) = doc.names(table).iter().position(|n| *n == from)
            {
                *status = match doc.rename(table, i, &to) {
                    Ok(()) => None,
                    Err(why) => Some((format!("not renamed: {why}"), false)),
                };
            }
            ui.add_space(16.0);
            ui.separator();
            rules_form(ui, doc);
        });
    });
    Ok(())
}

const GOOD: egui::Color32 = egui::Color32::from_rgb(140, 220, 130);
const BAD: egui::Color32 = egui::Color32::from_rgb(255, 120, 100);
const NEUTRAL: egui::Color32 = egui::Color32::from_rgb(235, 210, 120);

/// The test fight's setup for the selected `unit`: how many, against what, the seed; Fight
/// starts it with the rules and models as they are now (`rules`: `None` while the check
/// fails).
fn fight_form(
    ui: &mut egui::Ui,
    doc: &DataDoc,
    unit: &str,
    rules: Option<&game_core::Rules>,
    fight: &mut FightView,
    status: &mut Status,
) {
    // Clear of the view switch above.
    ui.add_space(18.0);
    ui.strong("Test fight");
    let units = doc.names(Table::Units);
    if !units.contains(&fight.opponent) {
        // Another armed unit if there is one, else itself.
        fight.opponent = (doc.units.units.iter())
            .find(|u| u.name != unit && u.weapon.is_some())
            .map_or(unit, |u| u.name.as_str())
            .to_owned();
    }
    ui.horizontal(|ui| {
        ui.label(format!("{unit} ×"));
        ui.add(egui::DragValue::new(&mut fight.count).range(1..=fight::MAX_COUNT));
        ui.label("against as many");
        egui::ComboBox::from_id_salt("fight opponent")
            .selected_text(fight.opponent.as_str())
            .show_ui(ui, |ui| {
                for name in &units {
                    ui.selectable_value(&mut fight.opponent, name.clone(), name);
                }
            });
    });
    ui.horizontal(|ui| {
        ui.label("seed")
            .on_hover_text("places the units; the same seed gives the same fight");
        ui.add(egui::DragValue::new(&mut fight.seed));
        let start = ui
            .add_enabled(rules.is_some(), egui::Button::new("Fight"))
            .on_hover_text("run it in a small arena, shown live; the values need not be saved")
            .on_disabled_hover_text("the values must pass the check first");
        if start.clicked()
            && let Some(rules) = rules
        {
            match doc.recipes() {
                Ok(recipes) => fight.start(rules.clone(), recipes, unit),
                Err(why) => *status = Some((format!("no fight: {why}"), false)),
            }
        }
    });
}

/// The names forms choose from, and the names taken in each table.
struct Lists {
    units: Vec<String>,
    armours: Vec<String>,
    weapons: Vec<String>,
    buildings: Vec<String>,
}

impl Lists {
    fn of(doc: &DataDoc) -> Lists {
        Lists {
            units: doc.names(Table::Units),
            armours: doc.names(Table::Armours),
            weapons: doc.names(Table::Weapons),
            buildings: doc.names(Table::Buildings),
        }
    }
}

/// A rename asked for in a form's name field.
#[derive(Clone, Debug)]
struct Rename {
    table: Table,
    from: String,
    to: String,
}

/// The text in the name field, for the entry named `from` of `table`. One for all forms, so
/// a name typed and left by picking another entry is still committed.
#[derive(Clone, Debug)]
struct NameEdit {
    table: Table,
    from: String,
    text: String,
}

/// A two-column form: label (with a hover hint), then the field. Returns the rename asked for
/// in its name field, if any.
fn form(ui: &mut egui::Ui, id: &str, rows: impl FnOnce(&mut Form<'_>)) -> Option<Rename> {
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([16.0, 6.0])
        .show(ui, |ui| {
            let mut f = Form { ui, rename: None };
            rows(&mut f);
            f.rename
        })
        .inner
}

struct Form<'a> {
    ui: &'a mut egui::Ui,
    rename: Option<Rename>,
}

impl Form<'_> {
    fn label(&mut self, label: &str, hint: &str) {
        self.ui.label(label).on_hover_text(hint);
    }

    /// The entry's name: typing edits a copy (red while empty or taken), which renames the
    /// entry when the field is left.
    fn name(&mut self, table: Table, current: &str, taken: &[String], hint: &str) {
        self.label("name", hint);
        let id = egui::Id::new("designer name");
        let stored: Option<NameEdit> = self.ui.data_mut(|d| d.get_temp(id));
        let fresh = || NameEdit {
            table,
            from: current.to_owned(),
            text: current.to_owned(),
        };
        let mut edit = match stored {
            Some(edit) if edit.table == table && edit.from == current => edit,
            Some(left) => {
                // Typed into while another entry was shown, and left by picking this one.
                if left.text.trim() != left.from {
                    self.rename = Some(Rename {
                        table: left.table,
                        from: left.from,
                        to: left.text,
                    });
                }
                fresh()
            }
            None => fresh(),
        };
        let name = edit.text.trim();
        let bad = name.is_empty() || (name != current && taken.iter().any(|n| n == name));
        let response = self
            .ui
            .add(egui::TextEdit::singleline(&mut edit.text).text_color_opt(bad.then_some(BAD)));
        if response.lost_focus() && edit.text.trim() != current {
            self.rename = Some(Rename {
                table,
                from: current.to_owned(),
                to: edit.text.clone(),
            });
            // Shown again from the name the entry has after the rename (or kept, if refused).
            edit = fresh();
        }
        self.ui.data_mut(|d| d.insert_temp(id, edit));
        self.ui.end_row();
    }

    fn number<N: egui::emath::Numeric>(
        &mut self,
        label: &str,
        hint: &str,
        value: &mut N,
        range: std::ops::RangeInclusive<N>,
    ) {
        self.label(label, hint);
        self.ui.add(egui::DragValue::new(value).range(range));
        self.ui.end_row();
    }

    fn decimal(&mut self, label: &str, hint: &str, value: &mut Decimal) {
        self.label(label, hint);
        decimal_field(self.ui, label, value);
        self.ui.end_row();
    }

    fn flag(&mut self, label: &str, hint: &str, value: &mut bool) {
        self.label(label, hint);
        self.ui.checkbox(value, "");
        self.ui.end_row();
    }

    fn choice(&mut self, label: &str, hint: &str, value: &mut String, options: &[String]) {
        self.label(label, hint);
        egui::ComboBox::from_id_salt(label)
            .selected_text(value.as_str())
            .show_ui(self.ui, |ui| {
                for option in options {
                    ui.selectable_value(value, option.clone(), option);
                }
            });
        self.ui.end_row();
    }

    fn optional_choice(
        &mut self,
        label: &str,
        hint: &str,
        value: &mut Option<String>,
        options: &[String],
    ) {
        self.label(label, hint);
        egui::ComboBox::from_id_salt(label)
            .selected_text(value.as_deref().unwrap_or("none"))
            .show_ui(self.ui, |ui| {
                ui.selectable_value(value, None, "none");
                for option in options {
                    ui.selectable_value(value, Some(option.clone()), option);
                }
            });
        self.ui.end_row();
    }

    fn heading(&mut self, text: &str) {
        self.ui.add_space(6.0);
        self.ui.strong(text);
        self.ui.end_row();
    }
}

/// A text field for a decimal: the value changes once the text reads as one; text that does
/// not stays (in red) while it is typed.
fn decimal_field(ui: &mut egui::Ui, salt: &str, value: &mut Decimal) {
    let id = ui.make_persistent_id(("decimal", salt));
    let mut text: String = ui
        .data_mut(|d| d.get_temp::<String>(id))
        .filter(|t| t.parse::<Decimal>().ok() == Some(*value))
        .unwrap_or_else(|| value.to_string());
    let valid = text.parse::<Decimal>().is_ok();
    let edit = egui::TextEdit::singleline(&mut text)
        .desired_width(80.0)
        .text_color_opt((!valid).then_some(BAD));
    if ui.add(edit).changed()
        && let Ok(parsed) = text.parse()
    {
        *value = parsed;
    }
    ui.data_mut(|d| d.insert_temp(id, text));
}

fn unit_form(ui: &mut egui::Ui, unit: &mut UnitDef, lists: &Lists) -> Option<Rename> {
    ui.heading(format!("Unit: {}", unit.name));
    form(ui, "unit", |f| {
        f.name(
            Table::Units,
            &unit.name,
            &lists.units,
            "identifier used by maps, missions and the client; renaming also renames its model",
        );
        f.decimal(
            "speed",
            "top speed in tiles per second at 1x game speed",
            &mut unit.speed,
        );
        f.number("health", "hit points", &mut unit.health, 1..=1_000_000);
        f.choice(
            "armour",
            "what it is hit as (from the armour list)",
            &mut unit.armour,
            &lists.armours,
        );
        f.optional_choice(
            "weapon",
            "what it fires; harvesters are never armed",
            &mut unit.weapon,
            &lists.weapons,
        );
        f.number(
            "sight",
            "how far it sees, in tiles",
            &mut unit.sight,
            1..=16,
        );
        f.heading("Harvester");
        let mut harvests = unit.harvester.is_some();
        f.flag(
            "harvests ore",
            "gathers ore and brings it to a refinery",
            &mut harvests,
        );
        match (harvests, &mut unit.harvester) {
            (true, None) => {
                unit.harvester = Some(HarvesterDef {
                    capacity: 500,
                    gather_rate: 50,
                    unload_rate: 200,
                });
            }
            (false, Some(_)) => unit.harvester = None,
            _ => {}
        }
        if let Some(h) = &mut unit.harvester {
            f.number(
                "capacity",
                "ore units carried when full",
                &mut h.capacity,
                1..=100_000,
            );
            f.number(
                "gather rate",
                "ore units gathered per second",
                &mut h.gather_rate,
                1..=10_000,
            );
            f.number(
                "unload rate",
                "ore units unloaded per second, one credit each",
                &mut h.unload_rate,
                1..=10_000,
            );
        }
        build_rows(f, &mut unit.build, false, lists);
    })
}

fn building_form(ui: &mut egui::Ui, building: &mut BuildingDef, lists: &Lists) -> Option<Rename> {
    ui.heading(format!("Building: {}", building.name));
    form(ui, "building", |f| {
        f.name(
            Table::Buildings,
            &building.name,
            &lists.buildings,
            "identifier used by maps, missions and the client; renaming carries through to \
             what is made at it and the AI's build order",
        );
        f.number(
            "width",
            "footprint, tiles east-west",
            &mut building.size.0,
            1..=16,
        );
        f.number(
            "height",
            "footprint, tiles north-south",
            &mut building.size.1,
            1..=16,
        );
        f.number("health", "hit points", &mut building.health, 1..=1_000_000);
        f.choice(
            "armour",
            "what it is hit as (from the armour list)",
            &mut building.armour,
            &lists.armours,
        );
        f.number(
            "sight",
            "how far it sees from the middle of its footprint, in tiles",
            &mut building.sight,
            1..=16,
        );
        f.number(
            "power",
            "supplied (positive) or used (negative) while it stands",
            &mut building.power,
            -100_000..=100_000,
        );
        f.flag(
            "refinery",
            "harvesters of its owner unload here",
            &mut building.refinery,
        );
        f.optional_choice(
            "weapon",
            "what it fires at enemies in range",
            &mut building.weapon,
            &lists.weapons,
        );
        f.flag(
            "wall",
            "a 1x1 wall segment: placed at once and paid then, no build time",
            &mut building.wall,
        );
        let wall = building.wall;
        build_rows(f, &mut building.build, wall, lists);
    })
}

/// The `build` rows: whether it is produced, where, for how much and how long (walls: no
/// time).
fn build_rows(f: &mut Form<'_>, build: &mut Option<BuildDef>, wall: bool, lists: &Lists) {
    f.heading("Production");
    let mut made = build.is_some();
    f.flag(
        "produced",
        "made in a building's queue; off: only placed by maps",
        &mut made,
    );
    match (made, &mut *build) {
        (true, None) => {
            *build = Some(BuildDef {
                at: lists.buildings.first().cloned().unwrap_or_default(),
                cost: 100,
                time: (!wall).then(|| "10".parse().expect("a decimal")),
            });
        }
        (false, Some(_)) => *build = None,
        _ => {}
    }
    if let Some(b) = build {
        f.choice(
            "made at",
            "the building whose queue makes it",
            &mut b.at,
            &lists.buildings,
        );
        f.number("cost", "credits", &mut b.cost, 0..=1_000_000);
        if wall {
            b.time = None;
        } else {
            let time = b
                .time
                .get_or_insert_with(|| "10".parse().expect("a decimal"));
            f.decimal("time", "seconds at 1x game speed", time);
        }
    }
}

fn weapon_form(ui: &mut egui::Ui, weapon: &mut WeaponDef, lists: &Lists) -> Option<Rename> {
    ui.heading(format!("Weapon: {}", weapon.name));
    form(ui, "weapon", |f| {
        f.name(
            Table::Weapons,
            &weapon.name,
            &lists.weapons,
            "identifier units and buildings name it by; renaming carries through to them",
        );
        f.number(
            "damage",
            "hit points a hit takes before armour",
            &mut weapon.damage,
            1..=1_000_000,
        );
        f.decimal(
            "range",
            "tiles, to a unit's centre or a building's nearest edge",
            &mut weapon.range,
        );
        f.decimal(
            "reload",
            "seconds between shots at 1x game speed",
            &mut weapon.reload,
        );
        f.decimal(
            "projectile speed",
            "tiles per second",
            &mut weapon.projectile_speed,
        );
        f.heading("Damage against armour (%)");
        for armour in &lists.armours {
            versus_row(f, &mut weapon.versus, armour);
        }
    })
}

/// One armour's percentage; armours not listed take 100.
fn versus_row(f: &mut Form<'_>, versus: &mut BTreeMap<String, u32>, armour: &str) {
    let mut pct = versus.get(armour).copied().unwrap_or(100);
    f.label(armour, "percent of the damage dealt to this armour type");
    if f.ui
        .add(egui::DragValue::new(&mut pct).range(0..=1000).suffix("%"))
        .changed()
    {
        versus.insert(armour.to_owned(), pct);
    }
    f.ui.end_row();
}

fn armour_form(ui: &mut egui::Ui, armour: &str, lists: &Lists) -> Option<Rename> {
    ui.heading(format!("Armour: {armour}"));
    form(ui, "armour", |f| {
        f.name(
            Table::Armours,
            armour,
            &lists.armours,
            "units and buildings name it in `armour`, weapons in `versus`; renaming carries \
             through to them",
        );
    })
}

/// The values that hold for the whole game.
fn rules_form(ui: &mut egui::Ui, doc: &mut DataDoc) {
    ui.heading("Rules for every type");
    form(ui, "rules", |f| {
        f.number(
            "build distance",
            "most tiles of gap between a new building and its owner's nearest",
            &mut doc.buildings.build_distance,
            0..=32,
        );
        f.number(
            "low power speed",
            "production and turret reload speed (%) a player short of power never drops below",
            &mut doc.buildings.low_power_min_speed,
            0..=100,
        );
        f.decimal(
            "chase range",
            "how far beyond its range a unit on attack-move or guard chases, in tiles",
            &mut doc.weapons.chase_range,
        );
        f.decimal(
            "wreck time",
            "seconds a destroyed unit's wreck stays (0: none)",
            &mut doc.weapons.wreck_time,
        );
        f.decimal(
            "ruin time",
            "seconds a destroyed building's ruin stays (0: none)",
            &mut doc.weapons.ruin_time,
        );
        f.decimal(
            "threat margin",
            "how far beyond an armed enemy's range harvesters keep away, in tiles",
            &mut doc.weapons.threat_margin,
        );
        f.decimal(
            "threat time",
            "seconds harvesters remember where they met an armed enemy",
            &mut doc.weapons.threat_time,
        );
    });
}
