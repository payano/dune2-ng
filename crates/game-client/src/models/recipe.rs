//! Model recipes: unit models described in a data file (`assets/data/models.ron`) and built
//! with the [kit](super::kit), instead of one Rust function per model (X-01).
//!
//! A recipe lists a model's parts ([`PartName`]), each made of kit shapes in the part's frame,
//! and the part's named mount points, where extras attach: extra shapes a model shows only
//! when asked for (later: upgrades and levels). Shapes name their colour from the file's
//! palette, can be mirrored left to right and repeated at more places, and can be whole
//! pieces (named groups of shapes shared by several models). Recipes are matched to unit types
//! by name. The file's own comments document every field.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use bevy::math::Affine3A;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use super::kit::{MeshBuilder, Paint, Shading};
use super::{Blueprint, ExtraBlueprint, PartBlueprint, PartName};

/// The model recipes file in the data directory.
pub const MODELS_FILE: &str = "models.ron";

/// The contents of [`MODELS_FILE`].
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ModelsFile {
    /// Named colours shapes are painted with.
    pub colours: BTreeMap<String, Colour>,
    /// Named groups of shapes a [`Form::Piece`] stands for.
    #[serde(default)]
    pub pieces: BTreeMap<String, Vec<Shape>>,
    pub models: Vec<Recipe>,
}

/// A palette colour as `models.ron` writes it: the file form of a [`Paint`], which the mesh
/// kit draws with (whose team colour is a [`TeamColour`](super::TeamColour)).
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum Colour {
    /// A fixed colour, sRGB components from 0 to 1.
    Rgb(f32, f32, f32),
    /// The team colour, darkened by the factor (1 = the team colour itself).
    Team(f32),
}

/// One model.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    /// The unit type (in `units.ron`) the model is for.
    pub name: String,
    /// Radius of the ring drawn under the unit when selected, in tiles.
    pub ring: f32,
    /// The parts, [`PartName::Body`] first.
    pub parts: Vec<PartRecipe>,
    /// Shapes shown only when asked for, each on a mount point.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extras: Vec<ExtraRecipe>,
}

/// One part of a model.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PartRecipe {
    pub name: PartName,
    /// Where the part's origin sits in the model (the turret's pivot, say).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub at: [f32; 3],
    /// Named points in the part's frame where extras attach.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub mounts: BTreeMap<String, [f32; 3]>,
    pub shapes: Vec<Shape>,
}

/// Shapes added to a model when asked for by name, at one of its mount points.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ExtraRecipe {
    pub name: String,
    /// The mount point (of any part) the shapes are placed relative to.
    pub mount: String,
    pub shapes: Vec<Shape>,
}

/// One kit shape (or a piece) and where it goes.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Shape {
    pub form: Form,
    /// Position of the shape's origin.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub at: [f32; 3],
    /// Rotation in degrees about X, then Y, then Z.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rot: [f32; 3],
    #[serde(default = "unit_scale", skip_serializing_if = "is_unit_scale")]
    pub scale: [f32; 3],
    /// A palette colour; none for a piece (its shapes have their own).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paint: Option<String>,
    /// Defaults to soft for cylinders, flat for the rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shading: Option<ShadingName>,
    /// Also adds the shape mirrored left to right (X to -X).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mirror: bool,
    /// More positions for the same shape, besides `at`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub copies: Vec<[f32; 3]>,
}

fn unit_scale() -> [f32; 3] {
    [1.0; 3]
}

// Defaults are left out when a file is written, as they are when written by hand.
fn is_zero(v: &[f32; 3]) -> bool {
    *v == [0.0; 3]
}

fn is_unit_scale(v: &[f32; 3]) -> bool {
    *v == [1.0; 3]
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if"
)]
fn is_nil(v: &f32) -> bool {
    *v == 0.0
}

/// Shading in the data file.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShadingName {
    Flat,
    Soft,
}

/// The kit primitives (see [`MeshBuilder`]).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum Form {
    /// A box of full extent `size`, edges chamfered by `bevel`.
    Box {
        size: [f32; 3],
        #[serde(default, skip_serializing_if = "is_nil")]
        bevel: f32,
    },
    /// A box whose top slopes from full height at -Z down to `low` at +Z.
    Wedge { size: [f32; 3], low: f32 },
    /// A prism or frustum along +Y.
    Prism {
        sides: u32,
        bottom: f32,
        top: f32,
        height: f32,
    },
    /// A round prism along +Y.
    Cylinder {
        segments: u32,
        radius: f32,
        height: f32,
    },
    /// A named group of shapes from the file's `pieces`, placed as one.
    Piece(String),
}

/// What is wrong with a models file.
#[derive(Debug)]
pub enum RecipeError {
    NoDataDir,
    Io(std::io::Error),
    Parse(ron::error::SpannedError),
    /// The file parses but has no models: units would have nothing to be drawn with.
    NoModels,
    /// In which model (or piece), and what.
    Invalid {
        model: String,
        problem: String,
    },
}

impl fmt::Display for RecipeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RecipeError::NoDataDir => write!(f, "no data directory with {MODELS_FILE}"),
            RecipeError::Io(e) => write!(f, "{MODELS_FILE}: {e}"),
            RecipeError::Parse(e) => write!(f, "{MODELS_FILE}: {e}"),
            RecipeError::NoModels => write!(f, "{MODELS_FILE}: no models"),
            RecipeError::Invalid { model, problem } => {
                write!(f, "{MODELS_FILE}: model '{model}': {problem}")
            }
        }
    }
}

impl std::error::Error for RecipeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            RecipeError::Io(e) => Some(e),
            RecipeError::Parse(e) => Some(e),
            RecipeError::NoDataDir | RecipeError::NoModels | RecipeError::Invalid { .. } => None,
        }
    }
}

/// Reads a models file as it stands, without checking its recipes.
///
/// # Errors
/// The text is not a models file.
pub fn parse_file(text: &str) -> Result<ModelsFile, RecipeError> {
    ron::Options::default()
        .with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME)
        .from_str(text)
        .map_err(RecipeError::Parse)
}

/// The checked recipes, ready to build: the client's resource for them.
#[derive(Resource, Debug, Clone)]
pub struct ModelRecipes {
    file: ModelsFile,
}

impl ModelRecipes {
    /// Parses and checks a models file.
    ///
    /// # Errors
    /// The text is not a models file, or a recipe is invalid (`ModelRecipes::check`).
    pub fn parse(text: &str) -> Result<ModelRecipes, RecipeError> {
        ModelRecipes::new(parse_file(text)?)
    }

    /// Checks `file`'s recipes.
    ///
    /// # Errors
    /// A recipe is invalid (`ModelRecipes::check`).
    pub fn new(file: ModelsFile) -> Result<ModelRecipes, RecipeError> {
        let recipes = ModelRecipes { file };
        recipes.check()?;
        Ok(recipes)
    }

    /// The whole file: palette, pieces and recipes.
    pub fn file(&self) -> &ModelsFile {
        &self.file
    }

    /// Loads [`MODELS_FILE`] from `dir`.
    ///
    /// # Errors
    /// Unreadable, or see [`ModelRecipes::parse`].
    pub fn load(dir: &Path) -> Result<ModelRecipes, RecipeError> {
        let text = std::fs::read_to_string(dir.join(MODELS_FILE)).map_err(RecipeError::Io)?;
        ModelRecipes::parse(&text)
    }

    /// Loads the shipped [`MODELS_FILE`] ([`game_data::find_data_dir`]).
    ///
    /// # Errors
    /// No data directory, or see [`ModelRecipes::load`].
    pub fn load_shipped() -> Result<ModelRecipes, RecipeError> {
        ModelRecipes::load(&game_data::find_data_dir().ok_or(RecipeError::NoDataDir)?)
    }

    /// The recipes, in file order (a model's index is its [`ModelKind`](super::ModelKind)).
    pub fn recipes(&self) -> &[Recipe] {
        &self.file.models
    }

    /// Every recipe makes a model: names unique, the body first and parts not repeated,
    /// known colours and pieces (pieces made only of plain shapes), shapes with a colour
    /// unless they are pieces, extras on known mount points with unique names, sizes not
    /// negative and at least three sides.
    fn check(&self) -> Result<(), RecipeError> {
        let file = &self.file;
        for (name, shapes) in &file.pieces {
            let invalid = |problem: String| RecipeError::Invalid {
                model: format!("piece {name}"),
                problem,
            };
            for shape in shapes {
                if matches!(shape.form, Form::Piece(_)) {
                    return Err(invalid("a piece cannot hold pieces".into()));
                }
                if let Some(problem) = self.shape_problem(shape) {
                    return Err(invalid(problem));
                }
            }
        }
        if file.models.is_empty() {
            return Err(RecipeError::NoModels);
        }
        for (i, recipe) in file.models.iter().enumerate() {
            let invalid = |problem: String| RecipeError::Invalid {
                model: recipe.name.clone(),
                problem,
            };
            if file.models[..i].iter().any(|r| r.name == recipe.name) {
                return Err(invalid("named twice".into()));
            }
            if recipe.parts.first().map(|p| p.name) != Some(PartName::Body) {
                return Err(invalid("the first part must be the Body".into()));
            }
            if recipe.ring.is_nan() || recipe.ring <= 0.0 {
                return Err(invalid(format!("ring {} is not positive", recipe.ring)));
            }
            let mut mounts = Vec::new();
            for (j, part) in recipe.parts.iter().enumerate() {
                if recipe.parts[..j].iter().any(|p| p.name == part.name) {
                    return Err(invalid(format!("part {:?} twice", part.name)));
                }
                for mount in part.mounts.keys() {
                    if mounts.contains(&mount) {
                        return Err(invalid(format!("mount '{mount}' twice")));
                    }
                    mounts.push(mount);
                }
                for shape in &part.shapes {
                    if let Some(problem) = self.shape_problem(shape) {
                        return Err(invalid(problem));
                    }
                }
            }
            for (j, extra) in recipe.extras.iter().enumerate() {
                if recipe.extras[..j].iter().any(|e| e.name == extra.name) {
                    return Err(invalid(format!("extra '{}' twice", extra.name)));
                }
                if !mounts.contains(&&extra.mount) {
                    return Err(invalid(format!(
                        "extra '{}' on unknown mount '{}'",
                        extra.name, extra.mount
                    )));
                }
                for shape in &extra.shapes {
                    if let Some(problem) = self.shape_problem(shape) {
                        return Err(invalid(problem));
                    }
                }
            }
        }
        Ok(())
    }

    /// What is wrong with `shape`, if anything: for [`RecipeError::Invalid`].
    fn shape_problem(&self, shape: &Shape) -> Option<String> {
        let negative = |v: &[f32]| v.iter().any(|&x| x.is_nan() || x < 0.0);
        match &shape.form {
            Form::Piece(name) => {
                if !self.file.pieces.contains_key(name) {
                    return Some(format!("unknown piece '{name}'"));
                }
                if shape.paint.is_some() || shape.shading.is_some() {
                    return Some(format!(
                        "piece '{name}' takes no paint or shading (its shapes have their own)"
                    ));
                }
                return None;
            }
            Form::Box { size, bevel } if negative(size) || negative(&[*bevel]) => {
                return Some(format!("box size {size:?} or bevel {bevel} negative"));
            }
            Form::Wedge { size, low } if negative(size) || negative(&[*low]) => {
                return Some(format!("wedge size {size:?} or low {low} negative"));
            }
            Form::Prism {
                sides,
                bottom,
                top,
                height,
            } if *sides < 3 || negative(&[*bottom, *top, *height]) => {
                return Some(format!("prism with {sides} sides or a negative size"));
            }
            Form::Cylinder {
                segments,
                radius,
                height,
            } if *segments < 3 || negative(&[*radius, *height]) => {
                return Some(format!(
                    "cylinder with {segments} segments or a negative size"
                ));
            }
            _ => {}
        }
        match &shape.paint {
            None => Some("a shape needs a paint".into()),
            Some(name) if !self.file.colours.contains_key(name) => {
                Some(format!("unknown colour '{name}'"))
            }
            Some(_) => None,
        }
    }

    /// The model built from `recipe`.
    pub fn blueprint(&self, recipe: &Recipe) -> Blueprint {
        let parts = recipe
            .parts
            .iter()
            .map(|part| {
                let mut builder = MeshBuilder::new();
                for shape in &part.shapes {
                    self.add_shape(&mut builder, shape, Affine3A::IDENTITY);
                }
                PartBlueprint {
                    name: part.name,
                    mount: Transform::from_translation(Vec3::from(part.at)),
                    meshes: builder.build(),
                }
            })
            .collect();
        let extras = recipe
            .extras
            .iter()
            .map(|extra| {
                let (part, point) = recipe
                    .parts
                    .iter()
                    .find_map(|p| Some((p.name, *p.mounts.get(&extra.mount)?)))
                    .expect("checked: the mount exists");
                let mut builder = MeshBuilder::new();
                let frame = Affine3A::from_translation(Vec3::from(point));
                for shape in &extra.shapes {
                    self.add_shape(&mut builder, shape, frame);
                }
                ExtraBlueprint {
                    name: extra.name.clone(),
                    part,
                    meshes: builder.build(),
                }
            })
            .collect();
        Blueprint { parts, extras }
    }

    /// Adds `shape` (every copy, mirrored too if asked) to `builder`, in `frame`. A mirrored
    /// shape is reflected across its frame's X = 0 plane (the part's, or the piece's it is in).
    fn add_shape(&self, builder: &mut MeshBuilder, shape: &Shape, frame: Affine3A) {
        let [rx, ry, rz] = shape.rot.map(f32::to_radians);
        let rotation = Quat::from_euler(EulerRot::XYZ, rx, ry, rz);
        let mirror = Affine3A::from_scale(Vec3::new(-1.0, 1.0, 1.0));
        for at in std::iter::once(&shape.at).chain(&shape.copies) {
            let local = Affine3A::from_scale_rotation_translation(
                Vec3::from(shape.scale),
                rotation,
                Vec3::from(*at),
            );
            let places = if shape.mirror {
                vec![local, mirror * local]
            } else {
                vec![local]
            };
            for place in places {
                let t = frame * place;
                match &shape.form {
                    Form::Piece(name) => {
                        for inner in &self.file.pieces[name] {
                            self.add_shape(builder, inner, t);
                        }
                    }
                    form => self.add_form(builder, form, t, shape),
                }
            }
        }
    }

    /// Adds one primitive at `t`, painted and shaded as `shape` says.
    fn add_form(&self, builder: &mut MeshBuilder, form: &Form, t: Affine3A, shape: &Shape) {
        let paint = match self.file.colours[shape.paint.as_ref().expect("checked")] {
            Colour::Rgb(r, g, b) => Paint::Fixed(Color::srgb(r, g, b)),
            Colour::Team(shade) => Paint::Team(shade),
        };
        let shading = |default| match shape.shading {
            Some(ShadingName::Flat) => Shading::Flat,
            Some(ShadingName::Soft) => Shading::Soft,
            None => default,
        };
        match *form {
            Form::Box { size, bevel } => {
                builder.bevel_box(t, Vec3::from(size), bevel, paint, shading(Shading::Flat));
            }
            Form::Wedge { size, low } => {
                builder.wedge(t, Vec3::from(size), low, paint, shading(Shading::Flat));
            }
            Form::Prism {
                sides,
                bottom,
                top,
                height,
            } => builder.prism(t, sides, bottom, top, height, paint, shading(Shading::Flat)),
            Form::Cylinder {
                segments,
                radius,
                height,
            } => builder.prism(
                t,
                segments,
                radius,
                radius,
                height,
                paint,
                shading(Shading::Soft),
            ),
            Form::Piece(_) => unreachable!("pieces are expanded by add_shape"),
        }
    }
}

/// A part's meshes, for tests elsewhere in the models module.
#[cfg(test)]
pub fn part_meshes(blueprint: &Blueprint, name: PartName) -> Option<&super::kit::PartMeshes> {
    blueprint
        .parts
        .iter()
        .find(|p| p.name == name)
        .map(|p| &p.meshes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINI: &str = r#"(
        colours: { "grey": Rgb(0.5, 0.5, 0.5), "team": Team(1.0) },
        pieces: { "post": [(form: Box(size: (0.1, 0.4, 0.1)), at: (0.0, 0.2, 0.0), paint: "grey")] },
        models: [(
            name: "cart",
            ring: 0.5,
            parts: [(name: Body, mounts: { "roof": (0.0, 0.3, 0.0) }, shapes: [
                (form: Box(size: (0.4, 0.2, 0.6), bevel: 0.02), at: (0.0, 0.1, 0.0), paint: "team"),
                (form: Piece("post"), at: (0.3, 0.0, 0.2), mirror: true, copies: [(0.3, 0.0, -0.2)]),
            ])],
            extras: [(name: "mast", mount: "roof", shapes: [
                (form: Cylinder(segments: 6, radius: 0.02, height: 0.3), paint: "grey"),
            ])],
        )],
    )"#;

    #[test]
    fn a_recipe_builds_its_parts_pieces_copies_mirrors_and_extras() {
        let recipes = ModelRecipes::parse(MINI).expect("valid");
        let bp = recipes.blueprint(&recipes.recipes()[0]);
        let body = part_meshes(&bp, PartName::Body).unwrap();
        // One team box; four posts (two places, each mirrored), 12 triangles a plain box.
        assert!(!body.team.is_empty());
        assert_eq!(body.fixed.triangles(), 4 * 12);
        let (lo, hi) = body.fixed.bounds().unwrap();
        assert!((lo.x + 0.35).abs() < 1e-5 && (hi.x - 0.35).abs() < 1e-5);
        assert!((lo.z + 0.25).abs() < 1e-5 && (hi.z - 0.25).abs() < 1e-5);
        // The extra stands on the roof mount, on the body.
        assert_eq!(bp.extras.len(), 1);
        assert_eq!(bp.extras[0].part, PartName::Body);
        let (lo, hi) = bp.extras[0].meshes.bounds().unwrap();
        assert!((lo.y - 0.3).abs() < 1e-5 && (hi.y - 0.6).abs() < 1e-5);
    }

    #[test]
    fn invalid_recipes_are_refused_with_the_model_and_problem() {
        let bad = |from: &str, to: &str| {
            let text = MINI.replacen(from, to, 1);
            assert_ne!(text, MINI, "{from}");
            ModelRecipes::parse(&text).unwrap_err().to_string()
        };
        assert!(bad("paint: \"team\"", "paint: \"pink\"").contains("unknown colour 'pink'"));
        assert!(bad("Piece(\"post\")", "Piece(\"pole\")").contains("unknown piece 'pole'"));
        assert!(bad("mount: \"roof\"", "mount: \"deck\"").contains("unknown mount 'deck'"));
        assert!(bad("name: Body", "name: Turret").contains("first part must be the Body"));
        assert!(bad("segments: 6", "segments: 2").contains("cylinder"));
        assert!(bad(", paint: \"grey\")]", ")]").contains("piece post"));
        assert!(bad("ring: 0.5", "ring: 0.0").contains("ring"));
        let err = bad("ring: 0.5", "ring: 0.5, wheels: 3");
        assert!(err.contains("wheels"), "{err}");
    }

    /// The shipped recipes, each with its blueprint.
    fn shipped() -> Vec<(String, Blueprint)> {
        let recipes = ModelRecipes::load_shipped().expect("shipped models.ron loads");
        (recipes.recipes().iter())
            .map(|r| (r.name.clone(), recipes.blueprint(r)))
            .collect()
    }

    /// The box around a model's parts (mounts are translations only), extras left out.
    fn bounds(bp: &Blueprint) -> (Vec3, Vec3) {
        (bp.parts.iter())
            .filter_map(|p| {
                let (lo, hi) = p.meshes.bounds()?;
                Some((lo + p.mount.translation, hi + p.mount.translation))
            })
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
            .expect("model has geometry")
    }

    #[test]
    fn every_shipped_model_has_team_colour_and_unit_normals() {
        for (name, bp) in shipped() {
            assert!(bp.parts.iter().any(|p| !p.meshes.team.is_empty()), "{name}");
            for part in &bp.parts {
                for n in part
                    .meshes
                    .fixed
                    .normals
                    .iter()
                    .chain(&part.meshes.team.normals)
                {
                    assert!((Vec3::from(*n).length() - 1.0).abs() < 1e-4, "{name}");
                }
            }
        }
    }

    #[test]
    fn shipped_models_stand_on_the_ground_and_fit_their_footprint() {
        for (name, bp) in shipped() {
            let (lo, hi) = bounds(&bp);
            assert!(lo.y.abs() < 0.01, "{name} bottom {}", lo.y);
            assert!(hi.y < 1.0, "{name} too tall");
            // Centred left to right; no more than a tile and a half long.
            assert!((lo.x + hi.x).abs() < 0.05, "{name} off centre");
            assert!(hi.x - lo.x < 1.0 && hi.z - lo.z < 1.5, "{name} too big");
        }
    }

    #[test]
    fn shipped_turrets_point_their_guns_forward() {
        for (name, bp) in shipped() {
            if let Some(turret) = part_meshes(&bp, PartName::Turret) {
                let (lo, hi) = turret.bounds().unwrap();
                // The gun sticks out forward (-Z), not backwards.
                assert!(lo.z < -0.4 && hi.z < 0.3, "{name}");
            }
        }
    }

    #[test]
    fn team_colour_covers_a_large_share_of_the_top_view() {
        // Area of upward-facing team triangles projected on the ground, over the footprint.
        let up_area = |m: &super::super::kit::MeshData| -> f32 {
            (m.indices.chunks(3))
                .map(|t| {
                    let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(m.positions[t[k] as usize]));
                    (b - a).cross(c - a).y.max(0.0) / 2.0
                })
                .sum()
        };
        for (name, bp) in shipped() {
            let team: f32 = bp.parts.iter().map(|p| up_area(&p.meshes.team)).sum();
            let (lo, hi) = bounds(&bp);
            let share = team / ((hi.x - lo.x) * (hi.z - lo.z));
            assert!(share > 0.3, "{name}: {share}");
        }
    }

    fn shipped_text() -> String {
        let dir = game_data::find_data_dir().expect("data dir");
        std::fs::read_to_string(dir.join(MODELS_FILE)).expect("readable")
    }

    #[test]
    fn the_shipped_file_is_written_back_unchanged() {
        let text = shipped_text();
        let file = parse_file(&text).expect("reads");
        let out = game_data::ron_edit::patch(&text, &file).expect("patches");
        assert_eq!(out, text);
    }

    #[test]
    fn one_changed_value_changes_one_line() {
        let text = shipped_text();
        let mut file = parse_file(&text).expect("reads");
        // The tank turret's skirt, lowered a little; and a shape mirrored.
        file.models[0].parts[1].shapes[1].at[1] = -0.03;
        let out = game_data::ron_edit::patch(&text, &file).expect("patches");
        let changed: Vec<(&str, &str)> = (text.lines().zip(out.lines()))
            .filter(|(a, b)| a != b)
            .collect();
        assert_eq!(text.lines().count(), out.lines().count());
        assert_eq!(changed.len(), 1, "{changed:?}");
        assert_eq!(
            changed[0].1.trim(),
            "at: (0.0, -0.03, 0.0), scale: (1.0, 1.0, 1.3), paint: \"team_dark\"),"
        );
        assert_eq!(parse_file(&out).expect("reads back"), file);

        // A field left at its default is not written; set, it is added beside the others.
        file.models[0].parts[1].shapes[1].mirror = true;
        let out = game_data::ron_edit::patch(&text, &file).expect("patches");
        assert!(
            out.contains("paint: \"team_dark\", mirror: true),"),
            "{out}"
        );
        assert_eq!(parse_file(&out).expect("reads back"), file);
    }

    #[test]
    fn the_shipped_recipes_load() {
        let recipes = ModelRecipes::load_shipped().expect("shipped models.ron loads");
        let names: Vec<&str> = recipes.recipes().iter().map(|r| r.name.as_str()).collect();
        assert!(
            names.contains(&"tank") && names.contains(&"harvester"),
            "{names:?}"
        );
    }
}
