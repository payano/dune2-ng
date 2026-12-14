//! The terrain: the map's height layer as chunked meshes with a blended ground material, and
//! ore as crystal clusters.
//!
//! - `surface`: heights and blend weights on a vertex grid (`surface::SUB` per tile),
//!   exact on walkable ground, reshaped on cliffs and mountains.
//! - `mesh`: chunk meshes with smooth normals and sharp cliff edges, at `mesh::LEVELS`
//!   levels of detail, with skirts that hide cracks between levels.
//! - `lod`: which level each chunk is drawn at, from its distance to the camera.
//! - `material`: the terrain material and its shader.
//! - `ore`: crystal clusters on ore tiles.
//!
//! The map is split into chunks of [`CHUNK_TILES`]² tiles (plus a ring of margin chunks
//! around it). `spawn` meshes them all, at the start and again for a new world (R). Each
//! frame after a tick, `sync` compares the map with what was last meshed
//! and rebuilds only the chunks a change can reach.
//!
//! Every chunk keeps a mesh per level; each frame `choose_levels` points it at the level its
//! distance to the camera calls for. Shadow passes draw the same mesh, so they use the same
//! level.

mod lod;
mod material;
mod mesh;
mod noise;
mod ore;
mod surface;

use std::time::Instant;

use bevy::light::NotShadowCaster;
use bevy::math::IRect;
use bevy::prelude::*;
use game_core::{Map, Terrain};

use crate::fog::{self, FoggedMaterial};
use crate::sim::Sim;
pub use material::TerrainMaterial;
use material::TerrainMaterialPlugin;
use mesh::ChunkMesh;
pub use mesh::LEVELS;
pub use surface::STEP_HEIGHT;

/// The height above the map's zero of the simulation's ground under map point `p` (tile
/// units), in world units: [`crate::sim::ground_steps`] times [`STEP_HEIGHT`]. What everything
/// drawn on the ground stands on.
pub fn ground_height(world: &game_core::World, p: Vec2) -> f32 {
    crate::sim::ground_steps(world, p) * STEP_HEIGHT
}

/// The map point `p` at `lift` world units over the simulation's ground ([`ground_height`]).
pub fn over_ground(world: &game_core::World, p: Vec2, lift: f32) -> Vec3 {
    Vec3::new(p.x, ground_height(world, p) + lift, p.y)
}
use surface::{MARGIN, SUB, Surface};

/// Tiles per chunk side.
pub const CHUNK_TILES: i32 = 32;

/// Draws the ground and the ore on it.
pub struct TerrainPlugin;

impl Plugin for TerrainPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(TerrainMaterialPlugin)
            .init_resource::<TerrainStats>()
            .add_systems(
                Update,
                (
                    clear_on_new_world,
                    spawn.run_if(not(resource_exists::<TerrainView>)),
                    sync,
                )
                    .chain(),
            )
            .add_systems(PostUpdate, choose_levels.after(TransformSystems::Propagate));
    }
}

/// Switches the terrain shader's fine detail (bump, dune ripples, ramp ruts) on or off, to
/// measure its cost.
pub fn set_fine_detail(materials: &mut Assets<TerrainMaterial>, on: bool) {
    for (_, material) in materials.iter_mut() {
        material.extension.params.map_size.z = if on { 1.0 } else { 0.0 };
    }
}

/// Draws every chunk at one level of detail instead of choosing by distance (for comparing
/// levels in screenshots).
#[derive(Resource, Debug, Clone, Copy)]
pub struct ForceLevel(pub usize);

/// Marks the crystal mesh of a chunk.
#[derive(Component)]
pub struct OreCrystals;

/// What the terrain currently draws, for the performance overlay.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq)]
pub struct TerrainStats {
    /// Ground triangles in the chunks drawn, skirts included (before frustum culling).
    pub triangles: usize,
    /// Chunks drawn at each level.
    pub chunks_at: [usize; LEVELS],
    /// Ore crystal triangles in the chunks drawn (before frustum culling).
    pub ore_triangles: usize,
}

/// What is drawn, and the map state it was drawn from.
#[derive(Resource)]
struct TerrainView {
    /// The [`Sim::generation`] of the world drawn.
    generation: u32,
    surface: Surface,
    seen: Seen,
    chunks: Vec<Chunk>,
    ore_material: Handle<FoggedMaterial>,
}

struct Chunk {
    /// Tiles covered (inclusive); margin chunks lie partly or wholly off the map.
    tiles: IRect,
    entity: Entity,
    /// One mesh per level of detail, finest first.
    levels: [Handle<Mesh>; LEVELS],
    triangles: [usize; LEVELS],
    /// How far each level strays from the full surface ([`mesh::level_error`]).
    errors: [f32; LEVELS],
    /// The level drawn.
    level: usize,
    /// World-space bounds of every level.
    bounds: (Vec3, Vec3),
    ore: Option<Ore>,
}

/// The crystals of a chunk: one entity, pointed at its near or far mesh.
struct Ore {
    entity: Entity,
    near: Handle<Mesh>,
    far: Handle<Mesh>,
    /// Triangles in the near and far mesh.
    triangles: [usize; 2],
    /// Whether the far mesh is drawn.
    far_now: bool,
}

/// Builds and spawns the crystals of `tiles`, near detail first; `None` without ore.
fn spawn_ore(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    material: &Handle<FoggedMaterial>,
    map: &Map,
    surface: &Surface,
    tiles: IRect,
) -> Option<Ore> {
    let near = ore::build_chunk(map, surface, tiles, ore::Detail::Near)?;
    let far = ore::build_chunk(map, surface, tiles, ore::Detail::Far)?;
    let triangles = |mesh: &Mesh| mesh.indices().map_or(0, |i| i.len() / 3);
    let triangles = [triangles(&near), triangles(&far)];
    let near = meshes.add(near);
    let entity = commands
        .spawn((
            Name::new("ore crystals"),
            OreCrystals,
            Mesh3d(near.clone()),
            MeshMaterial3d(material.clone()),
        ))
        .id();
    Some(Ore {
        entity,
        near,
        far: meshes.add(far),
        triangles,
        far_now: false,
    })
}

/// The meshes of one chunk at every level, finest first.
fn build_levels(surface: &Surface, tiles: IRect) -> [ChunkMesh; LEVELS] {
    std::array::from_fn(|level| ChunkMesh::build(surface, tiles, level))
}

fn level_errors(surface: &Surface, tiles: IRect) -> [f32; LEVELS] {
    std::array::from_fn(|level| mesh::level_error(surface, tiles, level))
}

/// Bounds of all vertices in `levels`.
fn bounds_of(levels: &[ChunkMesh]) -> (Vec3, Vec3) {
    levels
        .iter()
        .flat_map(|mesh| &mesh.positions)
        .fold((Vec3::MAX, Vec3::MIN), |(lo, hi), &p| {
            (lo.min(Vec3::from_array(p)), hi.max(Vec3::from_array(p)))
        })
}

/// The map layers as last meshed.
struct Seen {
    /// When it was meshed: the world's tick and the [`Sim::revision`] (map editor edits).
    at: (u64, u32),
    heights: Vec<u8>,
    terrain: Vec<Terrain>,
    ore_levels: Vec<u8>,
}

impl Seen {
    fn of(map: &Map, at: (u64, u32)) -> Seen {
        Seen {
            at,
            heights: map.height_layer().to_vec(),
            terrain: map.terrain_layer().to_vec(),
            ore_levels: map.ore_layer().iter().map(|&o| ore::ore_level(o)).collect(),
        }
    }
}

fn spawn(
    mut commands: Commands,
    sim: Res<Sim>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut terrain_materials: ResMut<Assets<TerrainMaterial>>,
    mut fogged_materials: ResMut<Assets<FoggedMaterial>>,
) {
    let started = Instant::now();
    let world = sim.world();
    let map = world.map();
    let surface = Surface::build(map);
    let ground_material = material::create(
        Vec2::new(map.width() as f32, map.height() as f32),
        &mut images,
        &mut terrain_materials,
    );
    let ore_material = fogged_materials.add(fog::fogged(StandardMaterial {
        base_color: Color::WHITE,
        emissive: LinearRgba::rgb(0.02, 0.09, 0.07),
        perceptual_roughness: 0.3,
        reflectance: 0.6,
        ..default()
    }));

    let mut chunks = Vec::new();
    let mut ore_triangles = 0;
    for tiles in chunk_rects(map) {
        let built = build_levels(&surface, tiles);
        let bounds = bounds_of(&built);
        let triangles = std::array::from_fn(|level| built[level].triangles());
        let errors = level_errors(&surface, tiles);
        let levels = built.map(|mesh| meshes.add(mesh.into_mesh()));
        let entity = commands
            .spawn((
                Name::new("terrain chunk"),
                Mesh3d(levels[0].clone()),
                MeshMaterial3d(ground_material.clone()),
            ))
            .id();
        let ore = spawn_ore(
            &mut commands,
            &mut meshes,
            &ore_material,
            map,
            &surface,
            tiles,
        );
        ore_triangles += ore.as_ref().map_or(0, |o| o.triangles[0]);
        chunks.push(Chunk {
            tiles,
            entity,
            levels,
            triangles,
            errors,
            level: 0,
            bounds,
            ore,
        });
    }
    info!(
        "terrain: {} chunks meshed at {LEVELS} levels in {:.0} ms; ore crystals {} triangles",
        chunks.len(),
        started.elapsed().as_secs_f64() * 1000.0,
        ore_triangles
    );
    commands.insert_resource(TerrainView {
        generation: sim.generation(),
        surface,
        seen: Seen::of(map, (world.tick(), sim.revision())),
        chunks,
        ore_material,
    });
}

/// When the world was replaced (a new map), removes everything drawn, so [`spawn`] draws the
/// new map from scratch.
fn clear_on_new_world(mut commands: Commands, sim: Res<Sim>, view: Option<Res<TerrainView>>) {
    let Some(view) = view else {
        return;
    };
    if view.generation == sim.generation() {
        return;
    }
    for chunk in &view.chunks {
        commands.entity(chunk.entity).despawn();
        if let Some(ore) = &chunk.ore {
            commands.entity(ore.entity).despawn();
        }
    }
    commands.remove_resource::<TerrainView>();
}

/// The chunks covering the map and its margin, row by row.
fn chunk_rects(map: &Map) -> Vec<IRect> {
    let lo = (-MARGIN).div_euclid(CHUNK_TILES);
    let hi = |side: i32| (side + MARGIN - 1).div_euclid(CHUNK_TILES);
    let domain = IRect::new(
        -MARGIN,
        -MARGIN,
        map.width() + MARGIN - 1,
        map.height() + MARGIN - 1,
    );
    let mut out = Vec::new();
    for cy in lo..=hi(map.height()) {
        for cx in lo..=hi(map.width()) {
            let rect = IRect::new(
                cx * CHUNK_TILES,
                cy * CHUNK_TILES,
                cx * CHUNK_TILES + CHUNK_TILES - 1,
                cy * CHUNK_TILES + CHUNK_TILES - 1,
            );
            out.push(rect.intersect(domain));
        }
    }
    out
}

/// Re-meshes the chunks a map change can reach, once per tick or map editor edit.
fn sync(
    mut commands: Commands,
    sim: Res<Sim>,
    view: Option<ResMut<TerrainView>>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let Some(mut view) = view else {
        return;
    };
    let world = sim.world();
    let now = (world.tick(), sim.revision());
    if now == view.seen.at {
        return;
    }
    let map = world.map();
    let changes = Changes::between(&view.seen, map);
    view.seen = Seen::of(map, now);
    let view = view.into_inner();

    let mut ore_dirty = changes.ore;
    if let Some(tiles) = changes.ground {
        let vertices = view.surface.update(map, tiles);
        for chunk in &mut view.chunks {
            // A mesh looks beyond its chunk: normals one cell of its level, skirt depths
            // [`mesh::SKIRT_REACH`] vertices along the edge.
            if !chunk_vertices(chunk.tiles)
                .inflate(mesh::SKIRT_REACH.max(mesh::step(LEVELS - 1)))
                .intersect(vertices)
                .is_empty()
            {
                let built = build_levels(&view.surface, chunk.tiles);
                chunk.bounds = bounds_of(&built);
                chunk.errors = level_errors(&view.surface, chunk.tiles);
                for (level, mesh) in built.into_iter().enumerate() {
                    chunk.triangles[level] = mesh.triangles();
                    // Replace the meshes in place: the chunk entity keeps its handles.
                    let _ = meshes.insert(&chunk.levels[level], mesh.into_mesh());
                }
            }
        }
        // Crystals sit on the ground: re-place them where it moved.
        let moved = IRect::new(
            vertices.min.x.div_euclid(SUB),
            vertices.min.y.div_euclid(SUB),
            vertices.max.x.div_euclid(SUB),
            vertices.max.y.div_euclid(SUB),
        );
        ore_dirty = Some(ore_dirty.map_or(moved, |r| r.union(moved)));
    }
    if let Some(tiles) = ore_dirty {
        for chunk in &mut view.chunks {
            if chunk.tiles.intersect(tiles).is_empty() {
                continue;
            }
            if let Some(old) = chunk.ore.take() {
                commands.entity(old.entity).despawn();
            }
            // Spawned near; the next level choice switches it to far if it should be.
            chunk.ore = spawn_ore(
                &mut commands,
                &mut meshes,
                &view.ore_material,
                map,
                &view.surface,
                chunk.tiles,
            );
        }
    }
}

/// Points each chunk at the level of detail its distance to the camera calls for.
fn choose_levels(
    view: Option<ResMut<TerrainView>>,
    camera: Query<(&Camera, &Projection, &GlobalTransform), With<Camera3d>>,
    force: Option<Res<ForceLevel>>,
    mut stats: ResMut<TerrainStats>,
    mut commands: Commands,
) {
    let Some(mut view) = view else {
        return;
    };
    let Ok((camera, projection, transform)) = camera.single() else {
        return;
    };
    let Projection::Perspective(perspective) = projection else {
        return;
    };
    let viewport_height = camera
        .physical_viewport_size()
        .map_or(lod::FALLBACK_VIEWPORT_HEIGHT, |size| size.y as f32);
    let pixels = lod::pixels_per_unit(viewport_height, perspective.fov);
    let eye = transform.translation();

    let mut now = TerrainStats::default();
    for chunk in &mut view.chunks {
        let (lo, hi) = chunk.bounds;
        let distance = eye.distance(eye.clamp(lo, hi));
        let level = match force.as_deref() {
            Some(&ForceLevel(level)) => level.min(LEVELS - 1),
            None => lod::choose(distance, pixels, &chunk.errors, chunk.level),
        };
        if let Some(ore) = &mut chunk.ore {
            let far = lod::ore_far(distance, pixels, ore.far_now);
            if far != ore.far_now {
                ore.far_now = far;
                let mut entity = commands.entity(ore.entity);
                if far {
                    // Shadows of 1–2 px crystals don't show; skip drawing them.
                    entity.insert((Mesh3d(ore.far.clone()), NotShadowCaster));
                } else {
                    entity.insert(Mesh3d(ore.near.clone()));
                    entity.remove::<NotShadowCaster>();
                }
            }
            now.ore_triangles += ore.triangles[usize::from(ore.far_now)];
        }
        if level != chunk.level {
            chunk.level = level;
            commands
                .entity(chunk.entity)
                .insert(Mesh3d(chunk.levels[level].clone()));
        }
        now.triangles += chunk.triangles[level];
        now.chunks_at[level] += 1;
    }
    if *stats != now {
        debug!(
            "terrain: {} triangles, chunks per level {:?}",
            now.triangles, now.chunks_at
        );
        *stats = now;
    }
}

/// The grid vertices of a chunk's tiles (inclusive).
fn chunk_vertices(tiles: IRect) -> IRect {
    IRect::new(
        tiles.min.x * SUB,
        tiles.min.y * SUB,
        (tiles.max.x + 1) * SUB,
        (tiles.max.y + 1) * SUB,
    )
}

/// Tiles whose drawing changed since the last mesh, as bounding rectangles (inclusive).
#[derive(Debug, PartialEq)]
struct Changes {
    /// Heights or terrain or ore presence: the ground mesh.
    ground: Option<IRect>,
    /// The number of crystal clusters.
    ore: Option<IRect>,
}

impl Changes {
    fn between(seen: &Seen, map: &Map) -> Changes {
        let (w, h) = (map.width(), map.height());
        let grow = |rect: &mut Option<IRect>, tiles: IRect| {
            let tiles = tiles.intersect(IRect::new(0, 0, w - 1, h - 1));
            *rect = Some(rect.map_or(tiles, |r| r.union(tiles)));
        };
        let mut ground = None;
        let mut ore = None;
        let corners = (w + 1) as usize;
        for (i, (&old, &new)) in seen.heights.iter().zip(map.height_layer()).enumerate() {
            if old != new {
                let (cx, cy) = ((i % corners) as i32, (i / corners) as i32);
                // Every tile that has this corner.
                grow(&mut ground, IRect::new(cx - 1, cy - 1, cx, cy));
            }
        }
        let tiles = w as usize;
        let layers = seen.terrain.iter().zip(map.terrain_layer());
        let ores = seen.ore_levels.iter().zip(map.ore_layer());
        for (i, ((&old_t, &new_t), (&old_level, &amount))) in layers.zip(ores).enumerate() {
            let (x, y) = ((i % tiles) as i32, (i / tiles) as i32);
            let tile = IRect::new(x, y, x, y);
            let new_level = ore::ore_level(amount);
            if old_t != new_t || (old_level > 0) != (new_level > 0) {
                grow(&mut ground, tile);
            }
            if old_level != new_level {
                grow(&mut ore, tile);
            }
        }
        Changes { ground, ore }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use game_core::{Rules, World};

    #[test]
    fn over_ground_lifts_from_the_sims_ground() {
        let mut map = Map::new(4, 4);
        for cy in 0..=4 {
            for cx in 0..=4 {
                map.set_corner_height(cx, cy, Map::STEPS_PER_LEVEL);
            }
        }
        let world = World::new(Rules::default(), map, 0);
        let at = over_ground(&world, Vec2::new(1.5, 2.5), 0.5);
        let ground = f32::from(Map::STEPS_PER_LEVEL) * STEP_HEIGHT;
        assert_eq!(at, Vec3::new(1.5, ground + 0.5, 2.5));
    }

    #[test]
    fn chunks_cover_map_and_margin_once() {
        let map = Map::new(70, 40);
        let rects = chunk_rects(&map);
        let mut covered = 0;
        for r in &rects {
            covered += (r.width() + 1) * (r.height() + 1);
        }
        assert_eq!(covered, (70 + 2 * MARGIN) * (40 + 2 * MARGIN));
        assert!(rects.iter().all(|r| r.width() < CHUNK_TILES));
    }

    #[test]
    fn changes_are_found_by_layer() {
        let mut map = Map::new(10, 8);
        map.set_ore(5, 5, 100);
        let seen = Seen::of(&map, (0, 0));
        assert_eq!(
            Changes::between(&seen, &map),
            Changes {
                ground: None,
                ore: None
            }
        );

        // Less ore, same cluster count: nothing to redraw.
        map.set_ore(5, 5, 50);
        assert_eq!(Changes::between(&seen, &map).ore, None);
        // A corner touches four tiles; terrain and ore one each.
        map.set_corner_height(3, 2, 4);
        map.set_terrain(8, 7, Terrain::Rock);
        map.set_ore(5, 5, 0);
        let changes = Changes::between(&seen, &map);
        assert_eq!(changes.ground, Some(IRect::new(2, 1, 8, 7)));
        assert_eq!(changes.ore, Some(IRect::new(5, 5, 5, 5)));
    }
}
