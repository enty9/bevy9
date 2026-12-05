use std::{
    cmp::Ordering,
    collections::{BinaryHeap, HashMap, HashSet},
    sync::atomic::{AtomicU64, Ordering as AtomicOrdering},
};

use bevy_asset::Asset;
use bevy_math::{DVec2, DVec3, Vec2, Vec3};
use bevy_reflect::TypePath;
use engine_assets::TilemapAsset;
use thiserror::Error;

const MAX_TRIANGLES: usize = 262_144;

/// Reason a navigation surface could not be baked.
#[derive(Debug, Error, PartialEq)]
pub enum BakeError {
    /// Input dimensions, indices or positions do not describe valid geometry.
    #[error("invalid navigation geometry: {0}")]
    Invalid(&'static str),
    /// More than two walkable triangles share an edge.
    #[error("non-manifold edge between vertices {0} and {1}")]
    NonManifold(u32, u32),
    /// The bake produced no walkable faces.
    #[error("no walkable faces")]
    Empty,
}

#[derive(Debug)]
struct Face {
    vertices: [u32; 3],
    center: DVec3,
    // Slot i connects across the edge from vertex i to vertex (i+1)%3.
    neighbors: [Option<usize>; 3],
}

/// A straight, convex-safe leg inside a single triangle.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Leg {
    pub face: usize,
    pub end: Vec3,
}

/// Immutable walkable surface. All queries and returned waypoints use mesh-local units.
#[derive(Asset, TypePath, Debug)]
pub struct NavMesh {
    pub(crate) revision: u64,
    xy: bool,
    vertices: Vec<Vec3>,
    faces: Vec<Face>,
}

impl NavMesh {
    /// Bakes triangulated polygons in the XY plane. Either winding is accepted.
    pub fn from_polygons(vertices: &[Vec2], triangles: &[[u32; 3]]) -> Result<Self, BakeError> {
        Self::bake(
            vertices.iter().map(|p| p.extend(0.)).collect(),
            triangles,
            None,
        )
    }

    /// Bakes Y-up indexed triangle geometry. Upward-facing triangles within the slope
    /// limit are walkable. Shared edges must use the same vertex indices; merely
    /// touching at a point or overlapping in projection does not connect two floors.
    pub fn from_geometry(
        vertices: Vec<Vec3>,
        triangles: &[[u32; 3]],
        max_slope_degrees: f32,
    ) -> Result<Self, BakeError> {
        if !(0.0..90.0).contains(&max_slope_degrees) {
            return Err(BakeError::Invalid("max_slope_degrees must be in [0, 90)"));
        }
        Self::bake(
            vertices,
            triangles,
            Some(f64::from(max_slope_degrees).to_radians().cos()),
        )
    }

    /// Bakes one top-down tilemap floor. Only painted, non-solid cells of the chosen
    /// layer are walkable. Coordinates match the centered, Y-up scene tile layout;
    /// `scale` includes both tile scale and the tileset import scale.
    pub fn from_tilemap(map: &TilemapAsset, layer: usize, scale: f32) -> Result<Self, BakeError> {
        map.validate()
            .map_err(|_| BakeError::Invalid("invalid tilemap"))?;
        let layer = map
            .layers
            .get(layer)
            .ok_or(BakeError::Invalid("missing tile layer"))?;
        if !scale.is_finite() || scale <= 0. || layer.tiles.len() > MAX_TRIANGLES / 2 {
            return Err(BakeError::Invalid(
                "invalid tile scale or excessive layer size",
            ));
        }
        let solid: HashSet<_> = layer
            .metadata
            .iter()
            .filter(|m| m.solid)
            .map(|m| m.tile_index)
            .collect();
        let w = layer.width;
        let h = layer.height;
        let stride = w + 1;
        let mut vertices = Vec::new();
        for y in 0..=h {
            for x in 0..=w {
                vertices.push(Vec3::new(
                    (x as f32 - w as f32 * 0.5) * map.tile_size[0] as f32 * scale,
                    (h as f32 * 0.5 - y as f32) * map.tile_size[1] as f32 * scale,
                    layer.z_offset,
                ));
            }
        }
        let mut triangles = Vec::new();
        for (i, tile) in layer.tiles.iter().enumerate() {
            if tile.is_some_and(|id| !solid.contains(&id)) {
                let i = i as u32;
                let a = (i / w) * stride + i % w;
                triangles.extend([[a, a + stride, a + 1], [a + 1, a + stride, a + stride + 1]]);
            }
        }
        Self::bake(vertices, &triangles, None)
    }

    fn bake(
        vertices: Vec<Vec3>,
        triangles: &[[u32; 3]],
        slope_cos: Option<f64>,
    ) -> Result<Self, BakeError> {
        if triangles.len() > MAX_TRIANGLES || vertices.len() > MAX_TRIANGLES * 3 {
            return Err(BakeError::Invalid(
                "surface exceeds triangle or vertex budget",
            ));
        }
        if vertices.iter().any(|v| !v.is_finite()) {
            return Err(BakeError::Invalid("non-finite vertex"));
        }
        let mut faces: Vec<Face> = Vec::new();
        let mut edges: HashMap<(u32, u32), (usize, usize)> = HashMap::new();
        for &idx in triangles {
            if idx.iter().any(|&i| i as usize >= vertices.len()) {
                return Err(BakeError::Invalid("vertex index out of bounds"));
            }
            let [a, b, c] = idx.map(|i| vertices[i as usize].as_dvec3());
            let normal = (b - a).cross(c - a);
            if normal.length_squared() == 0.
                || slope_cos.is_some_and(|cos| normal.y < cos * normal.length())
            {
                continue;
            }
            let id = faces.len();
            let mut face = Face {
                vertices: idx,
                center: (a + b + c) / 3.,
                neighbors: [None; 3],
            };
            for (slot, &i) in idx.iter().enumerate() {
                let j = idx[(slot + 1) % 3];
                let key = (i.min(j), i.max(j));
                if let Some(&(other, back)) = edges.get(&key) {
                    let neighbor: &mut Face = &mut faces[other];
                    if neighbor.neighbors[back].is_some() {
                        return Err(BakeError::NonManifold(key.0, key.1));
                    }
                    neighbor.neighbors[back] = Some(id);
                    face.neighbors[slot] = Some(other);
                } else {
                    edges.insert(key, (id, slot));
                }
            }
            faces.push(face);
        }
        if faces.is_empty() {
            return Err(BakeError::Empty);
        }
        static NEXT_BAKE: AtomicU64 = AtomicU64::new(1);
        Ok(Self {
            revision: NEXT_BAKE.fetch_add(1, AtomicOrdering::Relaxed),
            xy: slope_cos.is_none(),
            vertices,
            faces,
        })
    }

    /// Walkable triangles in mesh-local coordinates, e.g. for debug drawing.
    pub fn triangles(&self) -> impl ExactSizeIterator<Item = [Vec3; 3]> + '_ {
        self.faces
            .iter()
            .map(|f| f.vertices.map(|i| self.vertices[i as usize]))
    }

    fn locate(&self, query: Vec3, tolerance: f32) -> Option<(usize, Vec3)> {
        if !query.is_finite() || !tolerance.is_finite() || tolerance < 0. {
            return None;
        }
        let project = |p: DVec3| {
            if self.xy {
                DVec2::new(p.x, p.y)
            } else {
                DVec2::new(p.x, p.z)
            }
        };
        let mut nearest = None;
        let mut best = f64::INFINITY;
        for (i, vertices) in self.triangles().enumerate() {
            let [a, b, c] = vertices.map(|p| p.as_dvec3());
            let (ab, ac, aq) = (
                project(b - a),
                project(c - a),
                project(query.as_dvec3() - a),
            );
            let det = ab.perp_dot(ac);
            let (u, v) = (aq.perp_dot(ac) / det, ab.perp_dot(aq) / det);
            if u < 0. || v < 0. || u + v > 1. {
                continue;
            }
            let hit = a + u * (b - a) + v * (c - a);
            let delta = if self.xy {
                hit.z - f64::from(query.z)
            } else {
                hit.y - f64::from(query.y)
            };
            if delta.abs() <= f64::from(tolerance) && delta.abs() < best {
                best = delta.abs();
                nearest = Some((i, hit.as_vec3()));
            }
        }
        nearest
    }

    pub(crate) fn face_normal(&self, face: usize) -> Vec3 {
        let [a, b, c] = self.faces[face]
            .vertices
            .map(|i| self.vertices[i as usize].as_dvec3());
        let n = (b - a).cross(c - a).normalize().as_vec3();
        if self.xy {
            Vec3::Z
        } else {
            n
        }
    }

    // Both endpoints of a steering step must stay on the current convex face. Small
    // roundoff at shared edges is harmless; never snap a detour across a gap/floor.
    pub(crate) fn inside_face(&self, face: usize, p: Vec3) -> bool {
        let [a, b, c] = self.faces[face]
            .vertices
            .map(|i| self.vertices[i as usize].as_dvec3());
        let proj = |p: DVec3| {
            if self.xy {
                DVec2::new(p.x, p.y)
            } else {
                DVec2::new(p.x, p.z)
            }
        };
        let (ab, ac, ap) = (proj(b - a), proj(c - a), proj(p.as_dvec3() - a));
        let det = ab.perp_dot(ac);
        let (u, v) = (ap.perp_dot(ac) / det, ab.perp_dot(ap) / det);
        u >= -1e-7 && v >= -1e-7 && u + v <= 1. + 1e-7
    }

    /// Finds an A* corridor between projected endpoints, then routes through shared
    /// edge midpoints. Returns `None` outside the mesh, beyond the vertical projection
    /// tolerance, or on disconnected islands. Models a point agent (no radius erosion).
    #[must_use]
    pub fn find_path(&self, start: Vec3, goal: Vec3, tolerance: f32) -> Option<Vec<Vec3>> {
        let (start, legs) = self.corridor(start, goal, tolerance, 0.)?;
        let mut path: Vec<_> = std::iter::once(start)
            .chain(legs.into_iter().map(|l| l.end))
            .collect();
        path.dedup();
        Some(path)
    }

    pub(crate) fn corridor(
        &self,
        start: Vec3,
        goal: Vec3,
        tolerance: f32,
        radius: f32,
    ) -> Option<(Vec3, Vec<Leg>)> {
        let (source, start) = self.locate(start, tolerance)?;
        let (target, goal) = self.locate(goal, tolerance)?;
        let mut costs = vec![f64::INFINITY; self.faces.len()];
        let mut parents = vec![None; self.faces.len()];
        costs[source] = 0.;
        let mut open = BinaryHeap::from([Candidate {
            node: source,
            estimate: 0.,
            cost: 0.,
        }]);
        while let Some(Candidate { node, cost, .. }) = open.pop() {
            if cost > costs[node] {
                continue;
            }
            if node == target {
                let mut path = vec![Leg {
                    face: target,
                    end: goal,
                }];
                let mut current = target;
                while let Some((prev, slot)) = parents[current] {
                    let face: &Face = &self.faces[prev];
                    let a = self.vertices[face.vertices[slot] as usize].as_dvec3();
                    let b = self.vertices[face.vertices[(slot + 1) % 3] as usize].as_dvec3();
                    // Offset opposite traffic towards opposite sides of the same portal.
                    let edge = b - a;
                    let travel = self.faces[current].center - face.center;
                    let side = travel
                        .cross(self.face_normal(prev).as_dvec3())
                        .dot(edge)
                        .signum();
                    let fraction = (1.25 * f64::from(radius) / edge.length()).min(0.35);
                    path.push(Leg {
                        face: prev,
                        end: (a + edge * (0.5 + side * fraction)).as_vec3(),
                    });
                    current = prev;
                }
                path.reverse();
                return Some((start, path));
            }
            let face = &self.faces[node];
            for (slot, neighbor) in face.neighbors.iter().enumerate() {
                let Some(next) = *neighbor else { continue };
                let center = self.faces[next].center;
                let next_cost = cost + face.center.distance(center);
                if next_cost < costs[next] {
                    costs[next] = next_cost;
                    parents[next] = Some((node, slot));
                    open.push(Candidate {
                        node: next,
                        cost: next_cost,
                        estimate: next_cost + center.distance(self.faces[target].center),
                    });
                }
            }
        }
        None
    }
}

#[derive(Debug, PartialEq)]
struct Candidate {
    node: usize,
    estimate: f64,
    cost: f64,
}

impl Eq for Candidate {}
impl Ord for Candidate {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .estimate
            .total_cmp(&self.estimate)
            .then_with(|| self.node.cmp(&other.node))
            .then_with(|| other.cost.total_cmp(&self.cost))
    }
}
impl PartialOrd for Candidate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
