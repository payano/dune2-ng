//! M1-18 look prototype. Throwaway code: judges art style, terrain height and camera.
//!
//! Run: `cargo run --release -p look-proto` (windowed). Controls: WASD/arrows pan, wheel zoom,
//! Q/E rotate, Home resets north, Space replays the explosion, F12 saves a screenshot.
//! `--shots <dir>` renders a fixed set of views to PNGs and exits.

mod kit;
mod models;
mod noise;
mod terrain;

use std::f32::consts::{FRAC_PI_4, PI};
use std::path::PathBuf;

use bevy::anti_alias::taa::TemporalAntiAliasing;
use bevy::camera::Hdr;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::input::mouse::AccumulatedMouseScroll;
use bevy::light::CascadeShadowConfigBuilder;
use bevy::pbr::ScreenSpaceAmbientOcclusion;
use bevy::post_process::bloom::Bloom;
use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured, save_to_disk};
use bevy::window::WindowResolution;
use game_core::{MapGenParams, mapgen};

use terrain::HeightField;

const MAP_SIDE: i32 = 64;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let shots_dir = args
        .iter()
        .position(|a| a == "--shots")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);
    let seed = args
        .iter()
        .position(|a| a == "--seed")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(7u64);

    let map = mapgen::generate(&MapGenParams {
        width: MAP_SIDE,
        height: MAP_SIDE,
        seed,
        rock_pct: 30,
        mountain_pct: 7,
        dunes_pct: 18,
        ore_pct: 9,
    });

    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "look prototype".into(),
                resolution: WindowResolution::new(1600, 900),
                ..default()
            }),
            ..default()
        }))
        .insert_resource(ClearColor(Color::srgb(0.72, 0.62, 0.50)))
        .insert_resource(GlobalAmbientLight {
            color: Color::srgb(0.85, 0.9, 1.0),
            brightness: 380.0,
            ..default()
        })
        .insert_resource(HeightField::new(map))
        .insert_resource(Shots {
            dir: shots_dir,
            index: 0,
            frames: 0,
            saved: false,
        })
        .insert_resource(Boom {
            t: 0.0,
            running: true,
        })
        .add_systems(Startup, (setup_scene, setup_camera))
        .add_systems(
            Update,
            (
                camera_input,
                apply_camera,
                animate_boom,
                turret_sway,
                hotkeys,
                run_shots,
            )
                .chain(),
        )
        .run();
}

// ---------------------------------------------------------------------------------------------
// Scene

#[derive(Resource)]
struct Layout {
    ramp: Vec2,
    base: Vec2,
    army: Vec2,
    boom: Vec2,
}

#[derive(Component)]
struct Turret {
    phase: f32,
}

fn place(field: &HeightField, x: f32, z: f32, yaw: f32) -> Transform {
    let y = field.height_at(x, z);
    let n = field.normal_at(x, z);
    let tilt = Quat::from_rotation_arc(Vec3::Y, n);
    Transform::from_xyz(x, y, z).with_rotation(tilt * Quat::from_rotation_y(yaw))
}

/// Finds a 3×3 block of plateau (level 1) rock nearest the map centre, not on a ramp.
fn find_base(field: &HeightField) -> Vec2 {
    let mut best = (i32::MAX, 0, 0);
    let w = field.map.width();
    for y in 3..w - 6 {
        for x in 3..w - 6 {
            let ok = (y - 3..y + 6).all(|yy| {
                (x - 3..x + 6).all(|xx| {
                    if !field.map.in_bounds(xx, yy) {
                        return false;
                    }
                    let i = (yy * w + xx) as usize;
                    field.levels[i] == 1 && !field.ramp[i]
                })
            });
            if ok {
                let d = (x + 1 - w / 2).pow(2) + (y + 1 - w / 2).pow(2);
                if d < best.0 {
                    best = (d, x, y);
                }
            }
        }
    }
    Vec2::new(best.1 as f32 + 1.5, best.2 as f32 + 1.5)
}

/// Finds the low-ground ore tile nearest `near`.
fn find_ore(field: &HeightField, near: Vec2) -> Vec2 {
    let w = field.map.width();
    let mut best = (f32::MAX, near);
    for y in 0..w {
        for x in 0..w {
            let tile = field.map.get(x, y).unwrap();
            let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
            if tile.ore > 0 && field.levels[(y * w + x) as usize] == 0 {
                let d = p.distance(near);
                if d < best.0 {
                    best = (d, p);
                }
            }
        }
    }
    best.1
}

fn setup_scene(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    field: Res<HeightField>,
) {
    // Terrain.
    let ground = materials.add(StandardMaterial {
        base_color: Color::WHITE,
        perceptual_roughness: 0.92,
        reflectance: 0.2,
        ..default()
    });
    commands.spawn((
        Mesh3d(meshes.add(field.build_mesh())),
        MeshMaterial3d(ground),
    ));

    // Kit models use vertex colours; slightly glossy paint.
    let paint = materials.add(StandardMaterial {
        base_color: Color::WHITE,
        perceptual_roughness: 0.55,
        metallic: 0.1,
        ..default()
    });
    let crystal = materials.add(StandardMaterial {
        base_color: Color::WHITE,
        emissive: LinearRgba::rgb(0.05, 0.35, 0.3),
        perceptual_roughness: 0.15,
        reflectance: 0.8,
        ..default()
    });

    // Ore crystals, merged into one mesh.
    let mut ore = kit::MeshBuilder::default();
    let w = field.map.width();
    for y in 0..w {
        for x in 0..w {
            let tile = field.map.get(x, y).unwrap();
            if tile.ore == 0 {
                continue;
            }
            let (px, pz) = (x as f32 + 0.5, y as f32 + 0.5);
            let base = Vec3::new(px, field.height_at(px, pz), pz);
            models::crystals(
                &mut ore,
                base,
                f32::from(tile.ore) / 900.0,
                (y * w + x) as u32,
            );
        }
    }
    commands.spawn((Mesh3d(meshes.add(ore.build())), MeshMaterial3d(crystal)));

    // Boulders: scattered on rock, heavier along cliff feet, rare on sand.
    let mut rocks = kit::MeshBuilder::default();
    for y in 0..w {
        for x in 0..w {
            let tile = field.map.get(x, y).unwrap();
            let level = field.levels[(y * w + x) as usize];
            let near_cliff = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(dx, dy)| {
                field.map.in_bounds(x + dx, y + dy)
                    && field.levels[((y + dy) * w + x + dx) as usize] > level
            });
            let chance = match tile.terrain {
                game_core::Terrain::Rock => 0.35,
                game_core::Terrain::Mountain => 0.5,
                _ if near_cliff => 0.6,
                _ => 0.03,
            };
            let n = |k: i32| noise::cell(x * 3 + k, y, 555);
            for k in 0..3 {
                if n(k * 10) > chance {
                    continue;
                }
                let px = x as f32 + n(k * 10 + 1);
                let pz = y as f32 + n(k * 10 + 2);
                let size = 0.06 + n(k * 10 + 3).powi(2) * if near_cliff { 0.3 } else { 0.18 };
                let shade = 0.36 + n(k * 10 + 4) * 0.14;
                let t = Transform::from_xyz(px, field.height_at(px, pz) - size * 0.3, pz)
                    .with_rotation(Quat::from_euler(
                        EulerRot::XYZ,
                        n(k * 10 + 5) * 0.6,
                        n(k * 10 + 6) * 6.0,
                        n(k * 10 + 7) * 0.6,
                    ))
                    .with_scale(Vec3::new(
                        1.0,
                        0.55 + n(k * 10 + 8) * 0.4,
                        0.8 + n(k * 10 + 9) * 0.4,
                    ));
                rocks.prism(
                    t,
                    5,
                    size,
                    size * 0.55,
                    size * 1.1,
                    Color::srgb(shade + 0.06, shade, shade - 0.04),
                );
            }
        }
    }
    commands.spawn((
        Mesh3d(meshes.add(rocks.build())),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::WHITE,
            perceptual_roughness: 0.95,
            ..default()
        })),
    ));

    let base = find_base(&field);
    commands.spawn((
        Mesh3d(meshes.add(models::construction_yard(0))),
        MeshMaterial3d(paint.clone()),
        Transform::from_xyz(base.x, field.height_at(base.x, base.y) + 0.02, base.y),
    ));

    // Faction A: harvester on the nearest ore field, escorted by tanks and a buggy.
    let ore_at = find_ore(&field, base);
    commands.spawn((
        Mesh3d(meshes.add(models::harvester(0))),
        MeshMaterial3d(paint.clone()),
        place(&field, ore_at.x, ore_at.y, 0.7),
    ));
    let tank_a = models::tank(0);
    let (hull_a, turret_a) = (meshes.add(tank_a.hull), meshes.add(tank_a.turret));
    let tank_b = models::tank(1);
    let (hull_b, turret_b) = (meshes.add(tank_b.hull), meshes.add(tank_b.turret));
    let dir = (ore_at - base).normalize_or(Vec2::X);
    let side = Vec2::new(-dir.y, dir.x);
    let army = ore_at + dir * 2.5;
    let face = |d: Vec2| (-d.x).atan2(-d.y);
    let enemy_at = army + dir * 6.0;
    for (i, off) in [(-1.0f32, 0.0f32), (1.0, 0.3), (0.0, -1.1)]
        .iter()
        .enumerate()
    {
        let p = army + side * off.0 * 1.1 + dir * off.1;
        commands
            .spawn((
                Mesh3d(hull_a.clone()),
                MeshMaterial3d(paint.clone()),
                place(&field, p.x, p.y, face(dir) + 0.1 * i as f32),
            ))
            .with_child((
                Mesh3d(turret_a.clone()),
                MeshMaterial3d(paint.clone()),
                Transform::from_xyz(0.0, 0.33, 0.04),
                Turret { phase: i as f32 },
            ));
    }
    let bp = army - dir * 1.5 + side * 1.8;
    commands.spawn((
        Mesh3d(meshes.add(models::buggy(0))),
        MeshMaterial3d(paint.clone()),
        place(&field, bp.x, bp.y, face(dir) + 0.4),
    ));

    // Faction B: two tanks approaching; one more is the explosion's victim.
    for (i, off) in [-1.3f32, 1.2].iter().enumerate() {
        let p = enemy_at + side * *off;
        commands
            .spawn((
                Mesh3d(hull_b.clone()),
                MeshMaterial3d(paint.clone()),
                place(&field, p.x, p.y, face(-dir) + 0.15 * i as f32),
            ))
            .with_child((
                Mesh3d(turret_b.clone()),
                MeshMaterial3d(paint.clone()),
                Transform::from_xyz(0.0, 0.33, 0.04),
                Turret {
                    phase: 2.0 + i as f32,
                },
            ));
    }
    let boom = enemy_at - dir * 1.2 + side * 0.1;

    // Selection ring under the first faction A tank.
    let ring_p = army - side * 1.1;
    commands.spawn((
        Mesh3d(meshes.add(Annulus::new(0.5, 0.56).mesh().resolution(48))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.3, 1.0, 0.45),
            emissive: LinearRgba::rgb(0.3, 1.6, 0.5),
            unlit: true,
            ..default()
        })),
        Transform::from_xyz(
            ring_p.x,
            field.height_at(ring_p.x, ring_p.y) + 0.04,
            ring_p.y,
        )
        .with_rotation(Quat::from_rotation_x(-PI / 2.0)),
    ));

    spawn_boom(&mut commands, &mut meshes, &mut materials, &field, boom);

    // Sun: low-ish from the south-west so cliffs and models cast readable shadows.
    commands.spawn((
        DirectionalLight {
            color: Color::srgb(1.0, 0.94, 0.84),
            illuminance: 11_000.0,
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::from_xyz(0.0, 0.0, 0.0).looking_at(Vec3::new(0.55, -0.62, -0.55), Vec3::Y),
        CascadeShadowConfigBuilder {
            num_cascades: 4,
            first_cascade_far_bound: 12.0,
            maximum_distance: 140.0,
            ..default()
        }
        .build(),
    ));

    let ramp = field
        .ramp_sites
        .iter()
        .map(|r| {
            Vec2::new(
                r.x as f32 + 0.5 + r.dx as f32 * 1.5,
                r.y as f32 + 0.5 + r.dy as f32 * 1.5,
            )
        })
        .min_by(|a, b| a.distance(base).total_cmp(&b.distance(base)))
        .unwrap_or(base);
    commands.insert_resource(Layout {
        ramp,
        base,
        army,
        boom,
    });
}

// ---------------------------------------------------------------------------------------------
// Explosion: a fireball, smoke puffs, debris and a light flash, all driven by one clock.

#[derive(Resource)]
struct Boom {
    t: f32,
    running: bool,
}

#[derive(Component)]
enum BoomPart {
    Fire {
        delay: f32,
        size: f32,
    },
    Smoke {
        delay: f32,
        size: f32,
        drift: Vec3,
        mat: Handle<StandardMaterial>,
    },
    Debris {
        vel: Vec3,
        spin: Vec3,
    },
    Flash,
    Scorch,
}

#[derive(Component)]
struct BoomOrigin(Vec3);

fn spawn_boom(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    field: &HeightField,
    at: Vec2,
) {
    let origin = Vec3::new(at.x, field.height_at(at.x, at.y), at.y);
    let ball = meshes.add(Sphere::new(1.0).mesh().ico(1).unwrap());
    let fire = materials.add(StandardMaterial {
        base_color: Color::BLACK,
        emissive: LinearRgba::rgb(3.2, 0.75, 0.08),
        ..default()
    });
    let core = materials.add(StandardMaterial {
        base_color: Color::BLACK,
        emissive: LinearRgba::rgb(6.0, 2.6, 0.5),
        ..default()
    });

    // Wreck of the destroyed vehicle: a blackened hull.
    let wreck = models::tank(1);
    commands.spawn((
        Mesh3d(meshes.add(wreck.hull)),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.12, 0.11, 0.1),
            perceptual_roughness: 1.0,
            ..default()
        })),
        place(field, at.x, at.y, 2.2) * Transform::from_rotation(Quat::from_rotation_z(0.12)),
    ));
    commands.spawn((
        Mesh3d(meshes.add(Circle::new(1.0).mesh().resolution(24))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgba(0.05, 0.04, 0.03, 0.75),
            alpha_mode: AlphaMode::Blend,
            perceptual_roughness: 1.0,
            ..default()
        })),
        Transform::from_translation(origin + Vec3::Y * 0.03)
            .with_rotation(Quat::from_rotation_x(-PI / 2.0)),
        BoomPart::Scorch,
        BoomOrigin(origin),
    ));

    for i in 0..7 {
        let r = |k: u32| noise::cell(i, k as i32, 4242);
        commands.spawn((
            Mesh3d(ball.clone()),
            MeshMaterial3d(if i == 0 { core.clone() } else { fire.clone() }),
            Transform::from_translation(origin),
            Visibility::Hidden,
            BoomPart::Fire {
                delay: r(0) * 0.2,
                size: if i == 0 { 0.6 } else { 0.35 + r(1) * 0.35 },
            },
            BoomOrigin(origin + Vec3::new(r(2) - 0.5, r(3) * 0.4, r(4) - 0.5) * 0.6),
        ));
    }
    for i in 0..12 {
        let r = |k: u32| noise::cell(i, k as i32, 777);
        let mat = materials.add(StandardMaterial {
            base_color: Color::srgba(0.2, 0.18, 0.16, 0.8),
            alpha_mode: AlphaMode::Blend,
            perceptual_roughness: 1.0,
            ..default()
        });
        commands.spawn((
            Mesh3d(ball.clone()),
            MeshMaterial3d(mat.clone()),
            Transform::from_translation(origin),
            Visibility::Hidden,
            BoomPart::Smoke {
                delay: 0.3 + r(0) * 0.5,
                size: 0.25 + r(1) * 0.3,
                drift: Vec3::new(r(2) - 0.5 + 0.3, 0.6 + r(3) * 0.8, r(4) - 0.5),
                mat,
            },
            BoomOrigin(origin + Vec3::new(r(5) - 0.5, 0.1, r(6) - 0.5) * 0.5),
        ));
    }
    let chunk = meshes.add(Cuboid::new(0.07, 0.05, 0.09));
    let dark = materials.add(StandardMaterial {
        base_color: Color::srgb(0.15, 0.13, 0.12),
        emissive: LinearRgba::rgb(1.5, 0.4, 0.05),
        ..default()
    });
    for i in 0..14 {
        let r = |k: u32| noise::cell(i, k as i32, 99);
        let a = r(0) * PI * 2.0;
        commands.spawn((
            Mesh3d(chunk.clone()),
            MeshMaterial3d(dark.clone()),
            Transform::from_translation(origin),
            Visibility::Hidden,
            BoomPart::Debris {
                vel: Vec3::new(
                    a.cos() * (1.0 + r(1) * 2.0),
                    3.0 + r(2) * 3.0,
                    a.sin() * (1.0 + r(1) * 2.0),
                ),
                spin: Vec3::new(r(3), r(4), r(5)) * 15.0,
            },
            BoomOrigin(origin + Vec3::Y * 0.2),
        ));
    }
    commands.spawn((
        PointLight {
            color: Color::srgb(1.0, 0.6, 0.25),
            intensity: 0.0,
            range: 12.0,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_translation(origin + Vec3::Y * 0.8),
        BoomPart::Flash,
        BoomOrigin(origin + Vec3::Y * 0.8),
    ));
}

const BOOM_LOOP: f32 = 4.0;

type BoomQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static BoomPart,
        &'static BoomOrigin,
        &'static mut Transform,
        Option<&'static mut Visibility>,
        Option<&'static mut PointLight>,
    ),
>;

fn animate_boom(
    time: Res<Time>,
    mut boom: ResMut<Boom>,
    mut parts: BoomQuery<'_, '_>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if boom.running {
        boom.t = (boom.t + time.delta_secs()) % BOOM_LOOP;
    }
    let t = boom.t;
    for (part, origin, mut tf, vis, light) in &mut parts {
        let visible;
        match part {
            BoomPart::Fire { delay, size } => {
                let lt = t - delay;
                let life = 0.7;
                visible = (0.0..life).contains(&lt);
                if visible {
                    let k = lt / life;
                    let s = size * (0.4 + 1.6 * (1.0 - (1.0 - k).powi(3))) * (1.0 - k * 0.5);
                    tf.translation = origin.0 + Vec3::Y * (0.3 + k * 0.6);
                    tf.scale = Vec3::splat(s.max(0.01));
                }
            }
            BoomPart::Smoke {
                delay,
                size,
                drift,
                mat,
            } => {
                let lt = t - delay;
                let life = 3.0;
                visible = (0.0..life).contains(&lt);
                if visible {
                    let k = lt / life;
                    tf.translation =
                        origin.0 + *drift * (1.0 - (1.0 - k).powi(2)) * 1.6 + Vec3::Y * 0.3;
                    tf.scale = Vec3::splat(size * (0.5 + k * 1.8));
                    if let Some(mut m) = materials.get_mut(mat) {
                        let a = 0.85 * (1.0 - k).powf(1.5);
                        let glow = (1.0 - lt / 0.5).max(0.0);
                        m.base_color = Color::srgba(0.2, 0.18, 0.16, a);
                        m.emissive = LinearRgba::rgb(1.6 * glow, 0.4 * glow, 0.05 * glow);
                    }
                }
            }
            BoomPart::Debris { vel, spin } => {
                let lt = t - 0.02;
                visible = (0.0..1.6).contains(&lt);
                if visible {
                    let p = origin.0 + *vel * lt + Vec3::new(0.0, -9.0, 0.0) * lt * lt * 0.5;
                    tf.translation = p.with_y(p.y.max(origin.0.y - 0.15));
                    tf.rotation =
                        Quat::from_euler(EulerRot::XYZ, spin.x * lt, spin.y * lt, spin.z * lt);
                }
            }
            BoomPart::Flash => {
                if let Some(mut l) = light {
                    let k = (1.0 - t / 0.6).max(0.0);
                    l.intensity = 500_000.0 * k * k;
                }
                continue;
            }
            BoomPart::Scorch => {
                let k = (t / 0.3).min(1.0);
                tf.scale = Vec3::splat(0.2 + 0.9 * k);
                continue;
            }
        }
        if let Some(mut v) = vis {
            *v = if visible {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
        }
    }
}

fn turret_sway(time: Res<Time>, shots: Res<Shots>, mut q: Query<(&Turret, &mut Transform)>) {
    let t = if shots.dir.is_some() {
        0.0
    } else {
        time.elapsed_secs()
    };
    for (turret, mut tf) in &mut q {
        tf.rotation = Quat::from_rotation_y((t * 0.4 + turret.phase).sin() * 0.5);
    }
}

// ---------------------------------------------------------------------------------------------
// RTS camera: focus point on the ground, distance, yaw. Pitch steepens as it zooms out.

#[derive(Component)]
struct RtsCamera {
    focus: Vec2,
    distance: f32,
    yaw: f32,
    target_focus: Vec2,
    target_distance: f32,
    target_yaw: f32,
    pitch_override: Option<f32>,
}

const MIN_DIST: f32 = 5.0;
const MAX_DIST: f32 = 75.0;

impl RtsCamera {
    fn pitch(&self) -> f32 {
        if let Some(p) = self.pitch_override {
            return p;
        }
        let k = ((self.distance - MIN_DIST) / (MAX_DIST - MIN_DIST)).clamp(0.0, 1.0);
        let lo = 38f32.to_radians();
        let hi = 62f32.to_radians();
        lo + (hi - lo) * k.sqrt()
    }

    fn snap(&mut self) {
        self.focus = self.target_focus;
        self.distance = self.target_distance;
        self.yaw = self.target_yaw;
    }
}

fn setup_camera(mut commands: Commands) {
    let c = MAP_SIDE as f32 / 2.0;
    commands.spawn((
        Camera3d::default(),
        Projection::Perspective(PerspectiveProjection {
            fov: 40f32.to_radians(),
            far: 400.0,
            ..default()
        }),
        Hdr,
        Msaa::Off,
        TemporalAntiAliasing::default(),
        ScreenSpaceAmbientOcclusion::default(),
        Tonemapping::AgX,
        Bloom::NATURAL,
        DistanceFog {
            color: Color::srgb(0.72, 0.62, 0.50),
            directional_light_color: Color::srgba(1.0, 0.92, 0.75, 0.3),
            directional_light_exponent: 20.0,
            falloff: FogFalloff::Linear {
                start: 95.0,
                end: 210.0,
            },
        },
        RtsCamera {
            focus: Vec2::splat(c),
            distance: 40.0,
            yaw: 0.0,
            target_focus: Vec2::splat(c),
            target_distance: 40.0,
            target_yaw: 0.0,
            pitch_override: None,
        },
    ));
}

fn camera_input(
    keys: Res<ButtonInput<KeyCode>>,
    scroll: Res<AccumulatedMouseScroll>,
    time: Res<Time>,
    mut cam: Single<&mut RtsCamera>,
) {
    let dt = time.delta_secs();
    let mut pan = Vec2::ZERO;
    if keys.any_pressed([KeyCode::KeyW, KeyCode::ArrowUp]) {
        pan.y -= 1.0;
    }
    if keys.any_pressed([KeyCode::KeyS, KeyCode::ArrowDown]) {
        pan.y += 1.0;
    }
    if keys.any_pressed([KeyCode::KeyA, KeyCode::ArrowLeft]) {
        pan.x -= 1.0;
    }
    if keys.any_pressed([KeyCode::KeyD, KeyCode::ArrowRight]) {
        pan.x += 1.0;
    }
    if pan != Vec2::ZERO {
        let speed = cam.target_distance * 0.9 * dt;
        let rotated = Vec2::from_angle(-cam.yaw).rotate(pan.normalize());
        cam.target_focus += rotated * speed;
    }
    if keys.pressed(KeyCode::KeyQ) {
        cam.target_yaw -= 1.6 * dt;
    }
    if keys.pressed(KeyCode::KeyE) {
        cam.target_yaw += 1.6 * dt;
    }
    if keys.just_pressed(KeyCode::Home) {
        cam.target_yaw = 0.0;
    }
    if scroll.delta.y != 0.0 {
        cam.target_distance =
            (cam.target_distance * 0.88f32.powf(scroll.delta.y)).clamp(MIN_DIST, MAX_DIST);
    }
    let m = MAP_SIDE as f32;
    cam.target_focus = cam.target_focus.clamp(Vec2::ZERO, Vec2::splat(m));
}

fn apply_camera(
    time: Res<Time>,
    field: Res<HeightField>,
    mut q: Single<(&mut RtsCamera, &mut Transform)>,
) {
    let (ref mut cam, ref mut tf) = *q;
    let k = 1.0 - (-12.0 * time.delta_secs()).exp();
    cam.focus = cam.focus.lerp(cam.target_focus, k);
    cam.distance += (cam.target_distance - cam.distance) * k;
    cam.yaw += (cam.target_yaw - cam.yaw) * k;
    let ground = field.height_at(cam.focus.x, cam.focus.y);
    let focus = Vec3::new(cam.focus.x, ground, cam.focus.y);
    let pitch = cam.pitch();
    let back = Vec3::new(cam.yaw.sin(), 0.0, cam.yaw.cos());
    let pos = focus + back * cam.distance * pitch.cos() + Vec3::Y * cam.distance * pitch.sin();
    **tf = Transform::from_translation(pos).looking_at(focus, Vec3::Y);
}

// ---------------------------------------------------------------------------------------------
// Screenshots

#[derive(Resource)]
struct Shots {
    dir: Option<PathBuf>,
    index: usize,
    frames: u32,
    saved: bool,
}

struct View {
    name: &'static str,
    focus: Vec2,
    distance: f32,
    yaw: f32,
    pitch: Option<f32>,
    boom_t: f32,
}

fn views(layout: &Layout) -> Vec<View> {
    let mid = (layout.army + layout.boom) / 2.0;
    vec![
        View {
            name: "1-overview",
            focus: Vec2::splat(MAP_SIDE as f32 / 2.0),
            distance: 75.0,
            yaw: 0.0,
            pitch: None,
            boom_t: 0.25,
        },
        View {
            name: "2-mid",
            focus: (layout.base + layout.army) / 2.0,
            distance: 26.0,
            yaw: 0.35,
            pitch: None,
            boom_t: 0.3,
        },
        View {
            name: "3-battle-close",
            focus: mid,
            distance: 9.0,
            yaw: -0.5,
            pitch: None,
            boom_t: 0.42,
        },
        View {
            name: "4-base-close",
            focus: layout.base,
            distance: 8.5,
            yaw: 0.6,
            pitch: None,
            boom_t: 3.9,
        },
        View {
            name: "5-cliffs-low",
            focus: layout.base,
            distance: 16.0,
            yaw: 2.3,
            pitch: Some(24f32.to_radians()),
            boom_t: 1.2,
        },
        View {
            name: "7-ramp",
            focus: layout.ramp,
            distance: 12.0,
            yaw: 1.2,
            pitch: Some(30f32.to_radians()),
            boom_t: 3.9,
        },
        View {
            name: "6-rotated-mid",
            focus: mid,
            distance: 22.0,
            yaw: PI - FRAC_PI_4,
            pitch: None,
            boom_t: 0.5,
        },
    ]
}

fn hotkeys(
    mut commands: Commands,
    keys: Res<ButtonInput<KeyCode>>,
    mut boom: ResMut<Boom>,
    mut exit: MessageWriter<AppExit>,
    mut counter: Local<u32>,
) {
    if keys.just_pressed(KeyCode::Space) {
        boom.t = 0.0;
    }
    if keys.just_pressed(KeyCode::Escape) {
        exit.write(AppExit::Success);
    }
    if keys.just_pressed(KeyCode::F12) {
        *counter += 1;
        commands
            .spawn(Screenshot::primary_window())
            .observe(save_to_disk(format!("look-{}.png", *counter)));
    }
}

/// Frames to let TAA, SSAO and shadows settle before capturing.
const SETTLE_FRAMES: u32 = 45;

fn run_shots(
    mut commands: Commands,
    mut shots: ResMut<Shots>,
    layout: Res<Layout>,
    mut boom: ResMut<Boom>,
    mut cam: Single<&mut RtsCamera>,
    mut exit: MessageWriter<AppExit>,
) {
    let Some(dir) = shots.dir.clone() else { return };
    let views = views(&layout);
    if shots.index >= views.len() {
        exit.write(AppExit::Success);
        return;
    }
    let view = &views[shots.index];
    if shots.frames == 0 {
        boom.running = false;
        boom.t = view.boom_t;
        cam.target_focus = view.focus;
        cam.target_distance = view.distance;
        cam.target_yaw = view.yaw;
        cam.pitch_override = view.pitch;
        cam.snap();
        shots.saved = false;
    }
    shots.frames += 1;
    if shots.frames == SETTLE_FRAMES {
        std::fs::create_dir_all(&dir).expect("create shots dir");
        let path = dir.join(format!("{}.png", view.name));
        commands
            .spawn(Screenshot::primary_window())
            .observe(save_to_disk(path))
            .observe(|_: On<ScreenshotCaptured>, mut shots: ResMut<Shots>| shots.saved = true);
    }
    if shots.saved && shots.frames > SETTLE_FRAMES + 5 {
        shots.index += 1;
        shots.frames = 0;
    }
}
