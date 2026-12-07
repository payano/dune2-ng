//! The terrain: the map's height layer as chunked meshes with a blended ground material, and
//! ore as crystal clusters.
//!
//! - [`surface`]: heights and blend weights on a vertex grid ([`surface::SUB`] per tile),
//!   exact on walkable ground, reshaped on cliffs and mountains.
//! - [`mesh`]: chunk meshes with smooth normals and sharp cliff edges.
//! - [`material`]: the terrain material and its shader.
//! - [`ore`]: crystal clusters on ore tiles.
//!
//! The map is split into chunks of [`CHUNK_TILES`]² tiles (plus a ring of margin chunks
//! around it). Each frame after a tick, [`sync`] compares the map with what was last meshed
//! and rebuilds only the chunks a change can reach.

mod material;
mod mesh;
mod ore;
mod surface;

use std::time::Instant;

use bevy::math::IRect;
use bevy::prelude::*;
use game_core::{Map, Terrain};

use crate::sim::Sim;
use material::{TerrainMaterial, TerrainMaterialPlugin};
use mesh::ChunkMesh;
pub use surface::STEP_HEIGHT;
use surface::{MARGIN, SUB, Surface};

/// Tiles per chunk side.
pub const CHUNK_TILES: i32 = 32;

pub struct TerrainPlugin;

impl Plugin for TerrainPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(TerrainMaterialPlugin)
            .add_systems(Startup, spawn)
            .add_systems(Update, sync);
    }
}

/// What is drawn, and the map state it was drawn from.
#[derive(Resource)]
struct TerrainView {
    surface: Surface,
    seen: Seen,
    chunks: Vec<Chunk>,
    ore_material: Handle<StandardMaterial>,
}

struct Chunk {
    /// Tiles covered (inclusive); margin chunks lie partly or wholly off the map.
    tiles: IRect,
    ground: Handle<Mesh>,
    ore: Option<Entity>,
}

/// The map layers as last meshed.
struct Seen {
    tick: u64,
    heights: Vec<u8>,
    terrain: Vec<Terrain>,
    ore_levels: Vec<u8>,
}

impl Seen {
    fn of(map: &Map, tick: u64) -> Seen {
        Seen {
            tick,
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
    mut standard_materials: ResMut<Assets<StandardMaterial>>,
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
    let ore_material = standard_materials.add(StandardMaterial {
        base_color: Color::WHITE,
        emissive: LinearRgba::rgb(0.02, 0.09, 0.07),
        perceptual_roughness: 0.3,
        reflectance: 0.6,
        ..default()
    });

    let mut chunks = Vec::new();
    for tiles in chunk_rects(map) {
        let ground = meshes.add(ChunkMesh::build(&surface, tiles).into_mesh());
        commands.spawn((
            Name::new("terrain chunk"),
            Mesh3d(ground.clone()),
            MeshMaterial3d(ground_material.clone()),
        ));
        let ore = ore::build_chunk(map, &surface, tiles)
            .map(|mesh| spawn_ore(&mut commands, meshes.add(mesh), &ore_material));
        chunks.push(Chunk { tiles, ground, ore });
    }
    info!(
        "terrain: {} chunks meshed in {:.0} ms",
        chunks.len(),
        started.elapsed().as_secs_f64() * 1000.0
    );
    commands.insert_resource(TerrainView {
        surface,
        seen: Seen::of(map, world.tick()),
        chunks,
        ore_material,
    });
}

fn spawn_ore(
    commands: &mut Commands,
    mesh: Handle<Mesh>,
    material: &Handle<StandardMaterial>,
) -> Entity {
    commands
        .spawn((
            Name::new("ore crystals"),
            Mesh3d(mesh),
            MeshMaterial3d(material.clone()),
        ))
        .id()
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

/// Re-meshes the chunks a map change can reach, once per tick.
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
    if world.tick() == view.seen.tick {
        return;
    }
    let map = world.map();
    let changes = Changes::between(&view.seen, map);
    view.seen = Seen::of(map, world.tick());
    let view = view.into_inner();

    let mut ore_dirty = changes.ore;
    if let Some(tiles) = changes.ground {
        let vertices = view.surface.update(map, tiles);
        // Normals look one vertex beyond a chunk.
        let reach = vertices.inflate(1);
        for chunk in &view.chunks {
            if !chunk_vertices(chunk.tiles).intersect(reach).is_empty() {
                let mesh = ChunkMesh::build(&view.surface, chunk.tiles).into_mesh();
                // Replace the mesh in place: the chunk entity keeps its handle.
                let _ = meshes.insert(&chunk.ground, mesh);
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
                commands.entity(old).despawn();
            }
            chunk.ore = ore::build_chunk(map, &view.surface, chunk.tiles)
                .map(|mesh| spawn_ore(&mut commands, meshes.add(mesh), &view.ore_material));
        }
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
        let seen = Seen::of(&map, 0);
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
