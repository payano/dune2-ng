//! The form of each kind of entry the designer edits: unit, building, weapon and armour, and
//! the rules for every type. Each returns the rename asked for in its name field, if any.

use std::collections::BTreeMap;

use bevy_egui::egui;
use game_data::{ArcDef, BuildDef, BuildingDef, Decimal, HarvesterDef, UnitDef, WeaponDef};

use super::doc::{DataDoc, Table};
use super::form::{Form, Rename, form};

/// The names forms choose from, and the names taken in each table.
pub(super) struct Lists {
    units: Vec<String>,
    armours: Vec<String>,
    weapons: Vec<String>,
    buildings: Vec<String>,
    /// The highest base level the buildings file has: what an item can need at most.
    top_level: u8,
}

impl Lists {
    pub(super) fn of(doc: &DataDoc) -> Lists {
        Lists {
            units: doc.names(Table::Units),
            armours: doc.names(Table::Armours),
            weapons: doc.names(Table::Weapons),
            buildings: doc.names(Table::Buildings),
            top_level: doc.top_base_level(),
        }
    }
}

pub(super) fn unit_form(ui: &mut egui::Ui, unit: &mut UnitDef, lists: &Lists) -> Option<Rename> {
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

pub(super) fn building_form(
    ui: &mut egui::Ui,
    building: &mut BuildingDef,
    lists: &Lists,
) -> Option<Rename> {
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

/// The `build` rows: whether it is produced, where, for how much, how long (walls: no time)
/// and from which base level.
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
                needs_base: game_core::BaseLevel::FIRST.0,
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
        // A level above the top (the check says so) is shown as it is, not clamped unasked.
        let top = lists.top_level.max(b.needs_base);
        f.number(
            "needs base level",
            "the base level its owner must have to make it; levels are on the Buildings tab",
            &mut b.needs_base,
            game_core::BaseLevel::FIRST.0..=top,
        );
    }
}

pub(super) fn weapon_form(
    ui: &mut egui::Ui,
    weapon: &mut WeaponDef,
    lists: &Lists,
) -> Option<Rename> {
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
            "tiles per second over the ground",
            &mut weapon.projectile_speed,
        );
        arc_rows(f, &mut weapon.arc);
        f.heading("Damage against armour (%)");
        for armour in &lists.armours {
            versus_row(f, &mut weapon.versus, armour);
        }
    })
}

/// Whether the weapon lobs its shells, and if so how high and how near they must land.
fn arc_rows(f: &mut Form<'_>, arc: &mut Option<ArcDef>) {
    let mut lobs = arc.is_some();
    f.flag(
        "lobs shells",
        "fires in an arc to where the target was, over terrain in the way; \
         otherwise straight at the target, which ridges can stop",
        &mut lobs,
    );
    match (lobs, &*arc) {
        (true, None) => {
            // A gentle arc that must land within half a tile, to tune from.
            let half = Decimal::new(5, 1);
            *arc = Some(ArcDef {
                rise: half,
                hit_radius: half,
            });
        }
        (false, Some(_)) => *arc = None,
        _ => {}
    }
    if let Some(arc) = arc {
        f.decimal(
            "arc rise",
            "height steps the arc climbs over the straight line at its middle, per tile",
            &mut arc.rise,
        );
        f.decimal(
            "hit radius",
            "tiles from where the shell lands that the target may be and still take the hit",
            &mut arc.hit_radius,
        );
    }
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

pub(super) fn armour_form(ui: &mut egui::Ui, armour: &str, lists: &Lists) -> Option<Rename> {
    ui.heading(format!("Armour: {armour}"));
    form(ui, "armour", |f| {
        f.name(
            Table::Armours,
            armour,
            &lists.armours,
            "units and buildings name it in `armour`, weapons and the storm in `versus`; \
             renaming carries through to them",
        );
    })
}

/// The values that hold for the whole game.
pub(super) fn rules_form(ui: &mut egui::Ui, doc: &mut DataDoc) {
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
        f.number(
            "high ground sight",
            "extra tiles of sight per plateau level a unit or building stands at",
            &mut doc.weapons.high_ground_sight,
            0..=16,
        );
        f.decimal(
            "high ground range",
            "extra tiles of weapon range per level a shooter stands above its target (0 to 2)",
            &mut doc.weapons.high_ground_range,
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lays out `show` once, headless; what it returned.
    fn lay_out<R>(mut show: impl FnMut(&mut egui::Ui) -> R) -> R {
        let ctx = egui::Context::default();
        let mut out = None;
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| out = Some(show(ui)));
        out.expect("laid out")
    }

    #[test]
    fn every_shipped_entry_and_the_rules_lay_out_unchanged_with_no_rename() {
        let dir = game_data::find_data_dir().expect("shipped data");
        let mut doc = DataDoc::load(&dir).expect("loads");
        let lists = Lists::of(&doc);
        assert!(!lists.units.is_empty() && !lists.armours.is_empty());
        let before = (
            doc.units.clone(),
            doc.buildings.clone(),
            doc.weapons.clone(),
        );
        for unit in &mut doc.units.units {
            assert!(lay_out(|ui| unit_form(ui, unit, &lists)).is_none());
        }
        for building in &mut doc.buildings.buildings {
            assert!(lay_out(|ui| building_form(ui, building, &lists)).is_none());
        }
        for weapon in &mut doc.weapons.weapons {
            assert!(lay_out(|ui| weapon_form(ui, weapon, &lists)).is_none());
        }
        for armour in &lists.armours {
            assert!(lay_out(|ui| armour_form(ui, armour, &lists)).is_none());
        }
        lay_out(|ui| rules_form(ui, &mut doc));
        assert!(
            before
                == (
                    doc.units.clone(),
                    doc.buildings.clone(),
                    doc.weapons.clone()
                )
        );
        assert!(!doc.dirty());
    }

    #[test]
    fn a_versus_row_writes_nothing_until_changed() {
        let mut versus = BTreeMap::from([("heavy".to_owned(), 50)]);
        lay_out(|ui| {
            form(ui, "versus", |f| {
                versus_row(f, &mut versus, "heavy");
                versus_row(f, &mut versus, "light");
            })
        });
        // "light" is shown at 100 but not written: armours not listed take 100.
        assert_eq!(versus, BTreeMap::from([("heavy".to_owned(), 50)]));
    }
}
