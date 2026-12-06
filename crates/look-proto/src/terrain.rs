//! Height field and terrain mesh for the look prototype.
//!
//! The real elevation model (integer corner heights in the core) arrives with M1-19. Here the
//! client derives plateau levels from the 2D terrain kinds: sand and dunes are low ground, rock
//! forms a raised plateau, mountains rise above that. Cliffs drop steeply from every plateau edge;
//! a few edge tiles are marked as ramps and slope gently instead.

use bevy::asset::RenderAssetUsages;
use bevy::mesh::Indices;
use bevy::prelude::*;
use bevy::render::render_resource::PrimitiveTopology;
use game_core::{Map, Terrain};

use crate::noise;

/// World units per plateau level.
pub const LEVEL_HEIGHT: f32 = 0.9;
/// Mesh vertices per tile side.
const SUB: i32 = 4;
/// Tiles of plain sand drawn around the map so its edge doesn't end in a void.
pub const MARGIN: i32 = 40;

/// Terrain heights and kinds, queryable at any world point.
#[derive(Resource)]
pub struct HeightField {
    pub map: Map,
    /// Plateau level per tile.
    pub levels: Vec<i32>,
    /// Ramp tiles slope gently down to the level below.
    pub ramp: Vec<bool>,
    /// Each ramp: its top tile on the plateau and the downhill direction.
    pub ramp_sites: Vec<RampSite>,
    /// Heights on the vertex grid (including the margin), row-major.
    grid: Vec<f32>,
    grid_w: i32,
    /// Blurred "level >= 1, 2, 3" indicators per tile.
    fields: Vec<Vec<f32>>,
    ore_field: Vec<f32>,
}

impl HeightField {
    pub fn new(map: Map) -> HeightField {
        let (w, h) = (map.width(), map.height());
        let kind = |x: i32, y: i32| map.get(x, y).map(|t| t.terrain);
        let mut levels = vec![0; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                let level = match kind(x, y).unwrap() {
                    Terrain::Sand | Terrain::Dunes => 0,
                    Terrain::Rock => {
                        // Isolated rock specks stay flat; only solid areas become plateaus.
                        let solid = neighbours8(x, y)
                            .filter(|&(nx, ny)| {
                                matches!(kind(nx, ny), Some(Terrain::Rock | Terrain::Mountain))
                            })
                            .count();
                        i32::from(solid >= 5)
                    }
                    Terrain::Mountain => {
                        let mountains = neighbours8(x, y)
                            .filter(|&(nx, ny)| matches!(kind(nx, ny), Some(Terrain::Mountain)))
                            .count();
                        if mountains < 3 {
                            levels[(y * w + x) as usize] = 1;
                            continue;
                        }
                        let inner = neighbours8(x, y)
                            .all(|(nx, ny)| matches!(kind(nx, ny), Some(Terrain::Mountain)));
                        if inner { 3 } else { 2 }
                    }
                };
                levels[(y * w + x) as usize] = level;
            }
        }

        // Ramps: on straight stretches of plateau edge with open low ground in front, kept
        // sparse and spaced apart. Each is three tiles wide and runs out over three tiles.
        let lvl = |x: i32, y: i32| {
            if x >= 0 && y >= 0 && x < w && y < h {
                levels[(y * w + x) as usize]
            } else {
                -1
            }
        };
        let mut ramp = vec![false; levels.len()];
        let mut placed: Vec<RampSite> = Vec::new();
        for y in 0..h {
            for x in 0..w {
                if lvl(x, y) != 1 || noise::cell(x, y, 77) > 0.5 {
                    continue;
                }
                for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let (lx, ly) = (-dy, dx);
                    let edge_ok = (-1..=1).all(|k| {
                        let (ex, ey) = (x + lx * k, y + ly * k);
                        lvl(ex, ey) == 1
                            && lvl(ex - dx, ey - dy) == 1
                            && (1..=4).all(|s| lvl(ex + dx * s, ey + dy * s) == 0)
                    });
                    if !edge_ok
                        || placed
                            .iter()
                            .any(|r| (r.x - x).abs() + (r.y - y).abs() < 10)
                    {
                        continue;
                    }
                    placed.push(RampSite { x, y, dx, dy });
                    for k in -1..=1 {
                        ramp[((y + ly * k) * w + x + lx * k) as usize] = true;
                    }
                    break;
                }
            }
        }

        let mut field = HeightField {
            map,
            levels,
            ramp,
            ramp_sites: placed,
            grid: Vec::new(),
            grid_w: 0,
            fields: Vec::new(),
            ore_field: Vec::new(),
        };
        field.bake_fields();
        field.bake_grid();
        field
    }

    /// A per-tile field, softened with a [1 2 1] blur so plateau outlines come out rounded
    /// instead of following the tile grid in steps.
    fn blurred(&self, f: impl Fn(i32, i32) -> f32) -> Vec<f32> {
        let (w, h) = (self.map.width(), self.map.height());
        let raw: Vec<f32> = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .map(|(x, y)| f(x, y))
            .collect();
        let at = |x: i32, y: i32| {
            if x < 0 || y < 0 || x >= w || y >= h {
                0.0
            } else {
                raw[(y * w + x) as usize]
            }
        };
        let mut out = Vec::with_capacity(raw.len());
        for y in 0..h {
            for x in 0..w {
                let mut sum = 0.0;
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let k =
                            [1.0, 2.0, 1.0][(dx + 1) as usize] * [1.0, 2.0, 1.0][(dy + 1) as usize];
                        sum += at(x + dx, y + dy) * k;
                    }
                }
                out.push(sum / 16.0);
            }
        }
        out
    }

    fn bake_fields(&mut self) {
        let w = self.map.width();
        self.fields = (1..=3)
            .map(|l| {
                self.blurred(|x, y| f32::from(u8::from(self.levels[(y * w + x) as usize] >= l)))
            })
            .collect();
        self.ore_field =
            self.blurred(|x, y| f32::from(u8::from(self.map.get(x, y).unwrap().ore > 0)));
    }

    /// Bilinear sample of a per-tile field at a world point (tile centres at +0.5).
    fn sample(&self, field: &[f32], px: f32, pz: f32) -> f32 {
        let (w, h) = (self.map.width(), self.map.height());
        let (fx, fz) = (px - 0.5, pz - 0.5);
        let (x0, z0) = (fx.floor() as i32, fz.floor() as i32);
        let (tx, tz) = (fx - x0 as f32, fz - z0 as f32);
        let at = |x: i32, z: i32| {
            if x < 0 || z < 0 || x >= w || z >= h {
                0.0
            } else {
                field[(z * w + x) as usize]
            }
        };
        let top = at(x0, z0) + (at(x0 + 1, z0) - at(x0, z0)) * tx;
        let bottom = at(x0, z0 + 1) + (at(x0 + 1, z0 + 1) - at(x0, z0 + 1)) * tx;
        top + (bottom - top) * tz
    }

    /// Raw analytic height at a world point (tile units, x east, z south).
    fn analytic_height(&self, px: f32, pz: f32) -> f32 {
        // Wobble the outline so cliffs look eroded rather than drawn with a compass.
        let jitter = (noise::fbm(px * 0.9, pz * 0.9, 2, 5) - 0.5) * 0.28;
        let mut y = 0.0;
        for (i, field) in self.fields.iter().enumerate() {
            let m = self.sample(field, px, pz) + jitter;
            let width = if i == 0 { 0.07 } else { 0.1 };
            let s = smoothstep(0.5 - width, 0.5 + width, m);
            let step = if i == 0 {
                LEVEL_HEIGHT
            } else {
                LEVEL_HEIGHT * 1.3
            };
            y += s * step;
            if i == 1 {
                // Mountains get uneven peaks.
                y += s * noise::fbm(px * 0.3, pz * 0.3, 3, 9) * 1.2;
            }
        }
        // Ramps: a straight wedge from the plateau top down to the ground in front of it.
        for r in &self.ramp_sites {
            let Some((u, v)) = r.local(px, pz) else {
                continue;
            };
            let run = 3.2;
            let ramp_h = LEVEL_HEIGHT * (1.0 - (u + 0.2) / run).clamp(0.0, 1.0);
            // Steep side walls, like the cliffs they cut through.
            let side = (v - 1.4).max(0.0) * (LEVEL_HEIGHT / 0.3);
            y = y.max(ramp_h - side);
        }
        y
    }

    /// Weights of each terrain kind at a world point, bilinear between tile centres.
    fn kind_weights(&self, px: f32, pz: f32) -> [f32; 5] {
        // [sand, dunes, rock, mountain, ore]
        let mut out = [0.0; 5];
        let (fx, fz) = (px - 0.5, pz - 0.5);
        let (x0, z0) = (fx.floor() as i32, fz.floor() as i32);
        let (tx, tz) = (fx - x0 as f32, fz - z0 as f32);
        for (dx, dz, wgt) in [
            (0, 0, (1.0 - tx) * (1.0 - tz)),
            (1, 0, tx * (1.0 - tz)),
            (0, 1, (1.0 - tx) * tz),
            (1, 1, tx * tz),
        ] {
            let tile = self.map.get(x0 + dx, z0 + dz).unwrap_or_default();
            let k = tile.terrain as usize;
            out[k] += wgt;
            if tile.ore > 0 {
                out[4] += wgt;
            }
        }
        out
    }

    fn bake_grid(&mut self) {
        let (w, h) = (self.map.width(), self.map.height());
        let gw = (w + 2 * MARGIN) * SUB + 1;
        let gh = (h + 2 * MARGIN) * SUB + 1;
        let mut grid = Vec::with_capacity((gw * gh) as usize);
        for gy in 0..gh {
            for gx in 0..gw {
                let px = gx as f32 / SUB as f32 - MARGIN as f32;
                let pz = gy as f32 / SUB as f32 - MARGIN as f32;
                let mut y = self.analytic_height(px, pz);
                let kw = self.kind_weights(px, pz);
                // Dune ripples: long crests running roughly north-east.
                let warp = noise::fbm(px * 0.15, pz * 0.15, 2, 3) * 6.0;
                let ripple = ((px * 0.8 + pz * 0.5 + warp) * 1.3).sin() * 0.5 + 0.5;
                y += kw[1] * ripple * ripple * 0.32;
                // Gentle undulation everywhere, plus roughness on rock.
                y += (noise::fbm(px * 0.08, pz * 0.08, 3, 11) - 0.5) * 0.35;
                y += (kw[2] + kw[3]) * (noise::value(px * 2.5, pz * 2.5, 13) - 0.5) * 0.06;
                grid.push(y);
            }
        }
        self.grid = grid;
        self.grid_w = gw;
    }

    /// Height of the rendered surface at a world point (bilinear on the vertex grid).
    pub fn height_at(&self, px: f32, pz: f32) -> f32 {
        let gx = (px + MARGIN as f32) * SUB as f32;
        let gz = (pz + MARGIN as f32) * SUB as f32;
        let gh = self.grid.len() as i32 / self.grid_w;
        let x0 = (gx.floor() as i32).clamp(0, self.grid_w - 2);
        let z0 = (gz.floor() as i32).clamp(0, gh - 2);
        let (tx, tz) = (
            (gx - x0 as f32).clamp(0.0, 1.0),
            (gz - z0 as f32).clamp(0.0, 1.0),
        );
        let at = |x: i32, z: i32| self.grid[(z * self.grid_w + x) as usize];
        let top = at(x0, z0) + (at(x0 + 1, z0) - at(x0, z0)) * tx;
        let bottom = at(x0, z0 + 1) + (at(x0 + 1, z0 + 1) - at(x0, z0 + 1)) * tx;
        top + (bottom - top) * tz
    }

    /// Surface normal at a world point.
    pub fn normal_at(&self, px: f32, pz: f32) -> Vec3 {
        let e = 0.3;
        let dx = self.height_at(px + e, pz) - self.height_at(px - e, pz);
        let dz = self.height_at(px, pz + e) - self.height_at(px, pz - e);
        Vec3::new(-dx, 2.0 * e, -dz).normalize()
    }

    /// Builds the terrain mesh with per-vertex colours.
    pub fn build_mesh(&self) -> Mesh {
        let gw = self.grid_w;
        let gh = self.grid.len() as i32 / gw;
        let mut positions = Vec::with_capacity(self.grid.len());
        let mut colors = Vec::with_capacity(self.grid.len());
        for gy in 0..gh {
            for gx in 0..gw {
                let px = gx as f32 / SUB as f32 - MARGIN as f32;
                let pz = gy as f32 / SUB as f32 - MARGIN as f32;
                let y = self.grid[(gy * gw + gx) as usize];
                positions.push([px, y, pz]);
                colors.push(self.color_at(px, pz, y));
            }
        }
        let mut indices = Vec::with_capacity(((gw - 1) * (gh - 1) * 6) as usize);
        for gy in 0..gh - 1 {
            for gx in 0..gw - 1 {
                let i = (gy * gw + gx) as u32;
                let (r, d) = (1, gw as u32);
                // Alternate the diagonal so slopes don't show a uniform grain.
                if (gx + gy) % 2 == 0 {
                    indices.extend_from_slice(&[i, i + d, i + r, i + r, i + d, i + d + r]);
                } else {
                    indices.extend_from_slice(&[i, i + d, i + d + r, i, i + d + r, i + r]);
                }
            }
        }
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
        .with_inserted_indices(Indices::U32(indices));
        mesh.compute_smooth_normals();
        mesh
    }

    fn color_at(&self, px: f32, pz: f32, y: f32) -> [f32; 4] {
        let kw = self.kind_weights(px, pz);
        let sand = srgb(0.80, 0.62, 0.40);
        let dunes = srgb(0.86, 0.68, 0.44);
        let rock = srgb(0.50, 0.42, 0.36);
        let mountain = srgb(0.44, 0.37, 0.33);
        let mut c = sand * kw[0] + dunes * kw[1] + rock * kw[2] + mountain * kw[3];

        // Ore stains the ground a dark teal under the crystal fields.
        let ore = self.sample(&self.ore_field, px, pz)
            + (noise::fbm(px * 1.3, pz * 1.3, 2, 51) - 0.5) * 0.5;
        let stain = srgb(0.42, 0.50, 0.44);
        c = c.lerp(stain, smoothstep(0.25, 0.7, ore) * 0.75);

        // Large-scale tint variation so flat areas aren't uniform.
        let v = noise::fbm(px * 0.12, pz * 0.12, 3, 21);
        c *= 0.88 + v * 0.24;
        // Fine speckle.
        c *= 0.95 + noise::cell((px * 4.0) as i32, (pz * 4.0) as i32, 31) * 0.1;

        // Ramps: packed, darker ground with faint wheel ruts.
        let ramp = self.ramp_mask(px, pz);
        if ramp > 0.0 {
            let rut = 1.0 - 0.12 * (((px + pz) * 9.0).sin() * 0.5 + 0.5);
            c = c.lerp(srgb(0.58, 0.47, 0.37) * rut, ramp * 0.85);
        }
        // Cliff faces: steep slopes show layered rock (strata).
        let n = self.analytic_normal(px, pz);
        let steep = ((0.85 - n.y) / 0.35).clamp(0.0, 1.0);
        if steep > 0.0 {
            let band = (y * 7.0 + noise::value(px * 0.7, pz * 0.7, 41) * 3.0).sin() * 0.5 + 0.5;
            let cliff = srgb(0.40, 0.29, 0.22).lerp(srgb(0.58, 0.44, 0.32), band);
            c = c.lerp(cliff, steep);
        }
        [c.x, c.y, c.z, 1.0]
    }

    /// 0..1: how much a point lies on a ramp's running surface.
    fn ramp_mask(&self, px: f32, pz: f32) -> f32 {
        self.ramp_sites
            .iter()
            .filter_map(|r| r.local(px, pz))
            .map(|(u, v)| {
                smoothstep(1.5, 1.1, v) * smoothstep(-1.0, -0.3, u) * smoothstep(3.4, 2.6, u)
            })
            .fold(0.0, f32::max)
    }

    fn analytic_normal(&self, px: f32, pz: f32) -> Vec3 {
        let e = 0.12;
        let dx = self.analytic_height(px + e, pz) - self.analytic_height(px - e, pz);
        let dz = self.analytic_height(px, pz + e) - self.analytic_height(px, pz - e);
        Vec3::new(-dx, 2.0 * e, -dz).normalize()
    }
}

fn neighbours8(x: i32, y: i32) -> impl Iterator<Item = (i32, i32)> {
    (-1..=1)
        .flat_map(move |dy| (-1..=1).map(move |dx| (dx, dy)))
        .filter(|&(dx, dy)| dx != 0 || dy != 0)
        .map(move |(dx, dy)| (x + dx, y + dy))
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Vertex colours are linear; the palette is written in sRGB.
fn srgb(r: f32, g: f32, b: f32) -> Vec3 {
    let c = Color::srgb(r, g, b).to_linear();
    Vec3::new(c.red, c.green, c.blue)
}

/// A ramp down from plateau tile `(x, y)` in direction `(dx, dy)`.
#[derive(Clone, Copy)]
pub struct RampSite {
    pub x: i32,
    pub y: i32,
    pub dx: i32,
    pub dy: i32,
}

impl RampSite {
    /// The point in ramp coordinates: `u` downhill from the plateau edge, `v` across the ramp
    /// (absolute), or `None` when far away.
    fn local(&self, px: f32, pz: f32) -> Option<(f32, f32)> {
        let (ox, oz) = (px - self.x as f32 - 0.5, pz - self.y as f32 - 0.5);
        let u = ox * self.dx as f32 + oz * self.dy as f32 - 0.5;
        let v = (ox * -self.dy as f32 + oz * self.dx as f32).abs();
        ((-1.0..4.0).contains(&u) && v <= 2.4).then_some((u, v))
    }
}
