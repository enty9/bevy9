//! Procedural PBR-ready vegetation meshes (`GrassClump`, `Bush`, `StylizedTree`, `Rock`)
//! with vertex colors, upward-biased foliage normals, UVs, and tangents.

use bevy_asset::RenderAssetUsages;
use bevy_math::{ops, Vec3};
use bevy_mesh::{Indices, Mesh, PrimitiveTopology};

use crate::foliage_asset::FoliageMeshKind;

/// Builds the procedural [`Mesh`] corresponding to `kind`, or returns `None` for external glTF meshes.
#[must_use]
pub fn build_procedural_foliage_mesh(kind: &FoliageMeshKind) -> Option<Mesh> {
    match kind {
        FoliageMeshKind::GrassClump => Some(build_grass_clump_mesh()),
        FoliageMeshKind::Bush => Some(build_bush_mesh()),
        FoliageMeshKind::StylizedTree => Some(build_stylized_tree_mesh()),
        FoliageMeshKind::Rock => Some(build_rock_mesh()),
        FoliageMeshKind::GltfMesh { .. } => None,
    }
}

struct MeshBuilder {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl MeshBuilder {
    fn new() -> Self {
        Self {
            positions: Vec::new(),
            normals: Vec::new(),
            uvs: Vec::new(),
            colors: Vec::new(),
            indices: Vec::new(),
        }
    }

    fn push_vertex(&mut self, pos: Vec3, normal: Vec3, uv: [f32; 2], color: [f32; 4]) -> u32 {
        let idx = self.positions.len() as u32;
        self.positions.push(pos.to_array());
        self.normals.push(normal.normalize_or(Vec3::Y).to_array());
        self.uvs.push(uv);
        self.colors.push(color);
        idx
    }

    fn push_tri(&mut self, a: u32, b: u32, c: u32) {
        self.indices.extend_from_slice(&[a, b, c]);
    }

    #[expect(clippy::too_many_arguments, reason = "Internal cone primitive helper")]
    fn add_cone(
        &mut self,
        base_y: f32,
        height: f32,
        base_radius: f32,
        top_radius: f32,
        segments: u32,
        base_color: [f32; 4],
        top_color: [f32; 4],
        offset_xz: [f32; 2],
    ) {
        let segs = segments.max(3);
        let tip_y = base_y + height;
        for i in 0..segs {
            let a0 = (i as f32 / segs as f32) * core::f32::consts::TAU;
            let a1 = ((i + 1) as f32 / segs as f32) * core::f32::consts::TAU;
            let (s0, c0) = ops::sin_cos(a0);
            let (s1, c1) = ops::sin_cos(a1);

            let p0 = Vec3::new(offset_xz[0] + c0 * base_radius, base_y, offset_xz[1] + s0 * base_radius);
            let p1 = Vec3::new(offset_xz[0] + c1 * base_radius, base_y, offset_xz[1] + s1 * base_radius);
            let p2 = Vec3::new(offset_xz[0] + c1 * top_radius, tip_y, offset_xz[1] + s1 * top_radius);
            let p3 = Vec3::new(offset_xz[0] + c0 * top_radius, tip_y, offset_xz[1] + s0 * top_radius);

            let slope = (base_radius - top_radius) / height.max(1e-4);
            let n0 = Vec3::new(c0, slope.max(0.25), s0).normalize_or(Vec3::Y);
            let n1 = Vec3::new(c1, slope.max(0.25), s1).normalize_or(Vec3::Y);
            let u0 = i as f32 / segs as f32;
            let u1 = (i + 1) as f32 / segs as f32;

            let v0 = self.push_vertex(p0, n0, [u0, 1.0], base_color);
            let v1 = self.push_vertex(p1, n1, [u1, 1.0], base_color);
            let v2 = self.push_vertex(p2, n1, [u1, 0.0], top_color);
            let v3 = self.push_vertex(p3, n0, [u0, 0.0], top_color);

            // Outward CCW winding when viewed from outside (+X/+Z).
            self.push_tri(v0, v3, v2);
            self.push_tri(v0, v2, v1);
        }
    }

    #[expect(clippy::too_many_arguments, reason = "Internal deformed sphere helper")]
    fn add_deformed_sphere(
        &mut self,
        center: Vec3,
        radii: Vec3,
        rings: u32,
        sectors: u32,
        bottom_color: [f32; 4],
        top_color: [f32; 4],
        jaggedness: f32,
        seed: u32,
    ) {
        let rings = rings.max(3);
        let sectors = sectors.max(5);
        let base_index = self.positions.len() as u32;

        for r in 0..=rings {
            let v = r as f32 / rings as f32;
            let phi = v * core::f32::consts::PI;
            let (sin_phi, cos_phi) = ops::sin_cos(phi);
            let color = lerp_rgba(top_color, bottom_color, v);

            for s in 0..=sectors {
                let u = s as f32 / sectors as f32;
                let theta = u * core::f32::consts::TAU;
                let (sin_theta, cos_theta) = ops::sin_cos(theta);
                let dir = Vec3::new(sin_phi * cos_theta, cos_phi, sin_phi * sin_theta);
                let jitter = if jaggedness > 0.0 {
                    // Seam-safe deterministic perturbation based on unit direction.
                    let wave = ops::sin(dir.x * 5.3 + seed as f32)
                        * ops::cos(dir.y * 4.7 - seed as f32 * 0.5)
                        + ops::sin(dir.z * 6.1 + seed as f32 * 0.3) * 0.5;
                    1.0 + wave * jaggedness
                } else {
                    1.0
                };
                let pos = center + dir * radii * jitter;
                let normal = Vec3::new(
                    dir.x / radii.x.max(1e-3),
                    dir.y / radii.y.max(1e-3),
                    dir.z / radii.z.max(1e-3),
                )
                .normalize_or(Vec3::Y);
                self.push_vertex(pos, normal, [u, v], color);
            }
        }

        let stride = sectors + 1;
        for r in 0..rings {
            for s in 0..sectors {
                let i0 = base_index + r * stride + s;
                let i1 = i0 + 1;
                let i2 = i0 + stride;
                let i3 = i2 + 1;
                self.push_tri(i0, i1, i3);
                self.push_tri(i0, i3, i2);
            }
        }
    }

    fn finish(self) -> Mesh {
        let mut tangents = Vec::with_capacity(self.positions.len());
        for &n in &self.normals {
            let normal = Vec3::from_array(n);
            let ref_axis = if normal.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
            let t = normal.cross(ref_axis).normalize_or(Vec3::X);
            tangents.push([t.x, t.y, t.z, 1.0]);
        }

        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, self.colors);
        mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, tangents);
        mesh.insert_indices(Indices::U32(self.indices));
        mesh
    }
}

fn lerp_rgba(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
        a[3] + (b[3] - a[3]) * t,
    ]
}

/// Builds a crossed-blade grass clump mesh (7 double-sided curved blades with dark roots and bright tips).
#[must_use]
pub fn build_grass_clump_mesh() -> Mesh {
    let mut b = MeshBuilder::new();
    let root_col = [0.46, 0.56, 0.42, 1.0];
    let mid_col = [0.78, 0.88, 0.72, 1.0];
    let tip_col = [1.0, 1.0, 0.90, 1.0];

    let blade_configs: [(f32, f32, f32, f32, f32); 7] = [
        (0.0, 0.0, 0.0, 0.58, 0.14),
        (0.09, 0.05, 0.92, 0.52, 0.13),
        (-0.08, 0.07, 1.85, 0.56, 0.13),
        (0.07, -0.09, 2.75, 0.48, 0.12),
        (-0.09, -0.06, 3.65, 0.54, 0.13),
        (0.14, -0.02, 4.55, 0.44, 0.11),
        (-0.13, 0.01, 5.45, 0.46, 0.11),
    ];

    for (ox, oz, yaw, height, width) in blade_configs {
        let (sin_y, cos_y) = ops::sin_cos(yaw);
        let right = Vec3::new(cos_y, 0.0, sin_y) * (width * 0.5);
        let bend = Vec3::new(-sin_y, 0.0, cos_y) * (height * 0.24);
        let base = Vec3::new(ox, 0.0, oz);
        let mid = base + Vec3::Y * (height * 0.55) + bend * 0.35;
        let tip = base + Vec3::Y * height + bend;
        // Upward-biased normal produces soft backlit grass shading.
        let normal = Vec3::new(-sin_y * 0.35, 0.94, cos_y * 0.35).normalize_or(Vec3::Y);

        for side in [1.0_f32, -1.0_f32] {
            let n = if side > 0.0 {
                normal
            } else {
                Vec3::new(-normal.x, normal.y, -normal.z)
            };
            let bl = b.push_vertex(base - right, n, [0.0, 1.0], root_col);
            let br = b.push_vertex(base + right, n, [1.0, 1.0], root_col);
            let ml = b.push_vertex(mid - right * 0.65, n, [0.15, 0.45], mid_col);
            let mr = b.push_vertex(mid + right * 0.65, n, [0.85, 0.45], mid_col);
            let tp = b.push_vertex(tip, Vec3::Y, [0.5, 0.0], tip_col);

            if side > 0.0 {
                b.push_tri(bl, br, mr);
                b.push_tri(bl, mr, ml);
                b.push_tri(ml, mr, tp);
            } else {
                b.push_tri(bl, mr, br);
                b.push_tri(bl, ml, mr);
                b.push_tri(ml, tp, mr);
            }
        }
    }

    b.finish()
}

/// Builds a multi-lobed low-poly shrub/bush mesh.
#[must_use]
pub fn build_bush_mesh() -> Mesh {
    let mut b = MeshBuilder::new();
    let bot = [0.52, 0.62, 0.48, 1.0];
    let top = [1.0, 1.0, 0.92, 1.0];
    b.add_deformed_sphere(
        Vec3::new(0.0, 0.42, 0.0),
        Vec3::new(0.58, 0.46, 0.56),
        6,
        9,
        bot,
        top,
        0.10,
        11,
    );
    b.add_deformed_sphere(
        Vec3::new(0.32, 0.32, 0.22),
        Vec3::new(0.38, 0.33, 0.36),
        5,
        8,
        bot,
        top,
        0.10,
        29,
    );
    b.add_deformed_sphere(
        Vec3::new(-0.30, 0.34, -0.18),
        Vec3::new(0.40, 0.34, 0.38),
        5,
        8,
        bot,
        top,
        0.10,
        47,
    );
    b.finish()
}

/// Builds a stylized conifer tree mesh (brown bark trunk + 3 layered foliage tiers).
#[must_use]
pub fn build_stylized_tree_mesh() -> Mesh {
    let mut b = MeshBuilder::new();
    // Bark trunk.
    b.add_cone(
        0.0,
        1.55,
        0.22,
        0.11,
        7,
        [0.36, 0.23, 0.14, 1.0],
        [0.44, 0.29, 0.18, 1.0],
        [0.0, 0.0],
    );
    // 3 layered foliage canopy cones.
    b.add_cone(
        1.05,
        1.55,
        1.15,
        0.18,
        8,
        [0.18, 0.40, 0.18, 1.0],
        [0.29, 0.56, 0.25, 1.0],
        [0.0, 0.0],
    );
    b.add_cone(
        2.05,
        1.45,
        0.92,
        0.12,
        8,
        [0.20, 0.45, 0.20, 1.0],
        [0.33, 0.62, 0.27, 1.0],
        [0.0, 0.0],
    );
    b.add_cone(
        2.95,
        1.30,
        0.62,
        0.02,
        8,
        [0.24, 0.50, 0.22, 1.0],
        [0.40, 0.69, 0.31, 1.0],
        [0.0, 0.0],
    );
    b.finish()
}

/// Builds a natural faceted boulder/rock mesh.
#[must_use]
pub fn build_rock_mesh() -> Mesh {
    let mut b = MeshBuilder::new();
    b.add_deformed_sphere(
        Vec3::new(0.0, 0.26, 0.0),
        Vec3::new(0.58, 0.36, 0.50),
        5,
        7,
        [0.62, 0.60, 0.58, 1.0],
        [0.98, 0.98, 1.0, 1.0],
        0.16,
        73,
    );
    b.finish()
}
