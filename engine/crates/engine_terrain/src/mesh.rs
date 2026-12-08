//! Chunked terrain mesh generation, RGBA splatmap image construction, and `rapier3d` heightfield builder.

use bevy_asset::RenderAssetUsages;
use bevy_image::{Image, ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy_math::{Vec3, Vec4};
use bevy_mesh::{Indices, Mesh, PrimitiveTopology};
use bevy_render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use engine_physics::Collider3D;

use crate::terrain_asset::TerrainAsset;

/// Builds a single terrain chunk [`Mesh`] covering chunk coordinate `(chunk_row, chunk_col)`.
///
/// Vertex normals are sampled from the full [`TerrainAsset`] via central differences so adjacent
/// chunks have zero shading seams. Triangle diagonals run `(r, c + 1) -> (r + 1, c)`, matching
/// [`TerrainAsset::sample_height_local`] and `rapier3d` heightfields.
#[must_use]
pub fn build_chunk_mesh(terrain: &TerrainAsset, chunk_row: u32, chunk_col: u32) -> Mesh {
    let step = terrain.chunk_cells.max(2);
    let r_start = (chunk_row * step).min(terrain.rows - 1);
    let c_start = (chunk_col * step).min(terrain.columns - 1);
    let r_end = (r_start + step).min(terrain.rows - 1);
    let c_end = (c_start + step).min(terrain.columns - 1);

    let v_rows = (r_end - r_start + 1) as usize;
    let v_cols = (c_end - c_start + 1) as usize;
    let vert_count = v_rows * v_cols;
    let quad_count = (v_rows.saturating_sub(1)) * (v_cols.saturating_sub(1));

    let mut positions = Vec::with_capacity(vert_count);
    let mut normals = Vec::with_capacity(vert_count);
    let mut uvs = Vec::with_capacity(vert_count);
    let mut tangents = Vec::with_capacity(vert_count);
    let mut indices = Vec::with_capacity(quad_count * 6);

    let inv_cols = 1.0 / (terrain.columns - 1) as f32;
    let inv_rows = 1.0 / (terrain.rows - 1) as f32;

    for r in r_start..=r_end {
        let v = r as f32 * inv_rows;
        for c in c_start..=c_end {
            let u = c as f32 * inv_cols;
            let pos = terrain.vertex_position(r, c);
            let normal = terrain.vertex_normal(r, c);
            // Analytical tangent along +X orthogonalized against surface normal.
            let tangent_xyz = (Vec3::X - normal * normal.x).normalize_or(Vec3::X);
            positions.push([pos.x, pos.y, pos.z]);
            normals.push([normal.x, normal.y, normal.z]);
            uvs.push([u, v]);
            tangents.push([tangent_xyz.x, tangent_xyz.y, tangent_xyz.z, 1.0]);
        }
    }

    for lr in 0..v_rows.saturating_sub(1) {
        for lc in 0..v_cols.saturating_sub(1) {
            let i00 = (lr * v_cols + lc) as u32;
            let i10 = (lr * v_cols + lc + 1) as u32;
            let i01 = ((lr + 1) * v_cols + lc) as u32;
            let i11 = ((lr + 1) * v_cols + lc + 1) as u32;

            // CCW winding viewed from +Y with shared diagonal (i10 -> i01), matching rapier3d:
            // Triangle 1: (i00, i01, i10)
            // Triangle 2: (i10, i01, i11)
            indices.extend_from_slice(&[i00, i01, i10, i10, i01, i11]);
        }
    }

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, tangents);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

/// Builds the full set of `(chunk_coord, Mesh)` pairs covering `terrain`.
#[must_use]
pub fn build_all_chunk_meshes(terrain: &TerrainAsset) -> Vec<([u32; 2], Mesh)> {
    let [chunks_z, chunks_x] = terrain.chunk_grid();
    let mut out = Vec::with_capacity((chunks_z * chunks_x) as usize);
    for cr in 0..chunks_z {
        for cc in 0..chunks_x {
            out.push(([cr, cc], build_chunk_mesh(terrain, cr, cc)));
        }
    }
    out
}

/// Builds an `Rgba8Unorm` GPU splatmap [`Image`] of size `(columns, rows)` matching `terrain`.
#[must_use]
pub fn build_splat_image(terrain: &TerrainAsset) -> Image {
    let expected = (terrain.rows as usize) * (terrain.columns as usize);
    let mut data = Vec::with_capacity(expected * 4);
    if terrain.splat_weights.len() == expected {
        for &[r, g, b, a] in &terrain.splat_weights {
            data.extend_from_slice(&[r, g, b, a]);
        }
    } else {
        for _ in 0..expected {
            data.extend_from_slice(&[255, 0, 0, 0]);
        }
    }
    let mut image = Image::new(
        Extent3d {
            width: terrain.columns,
            height: terrain.rows,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Nearest,
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        ..Default::default()
    });
    image
}

/// Updates an existing splatmap [`Image`] in-place without reallocating the asset handle when
/// dimensions match. Returns `false` if dimensions changed and a fresh image should be inserted.
pub fn update_splat_image_in_place(image: &mut Image, terrain: &TerrainAsset) -> bool {
    if image.texture_descriptor.size.width != terrain.columns
        || image.texture_descriptor.size.height != terrain.rows
    {
        return false;
    }
    let expected = (terrain.rows as usize) * (terrain.columns as usize);
    let Some(dst) = image.data.as_mut() else {
        return false;
    };
    if dst.len() != expected * 4 {
        dst.resize(expected * 4, 0);
    }
    if terrain.splat_weights.len() == expected {
        for (i, &[r, g, b, a]) in terrain.splat_weights.iter().enumerate() {
            let base = i * 4;
            dst[base] = r;
            dst[base + 1] = g;
            dst[base + 2] = b;
            dst[base + 3] = a;
        }
    } else {
        for i in 0..expected {
            let base = i * 4;
            dst[base] = 255;
            dst[base + 1] = 0;
            dst[base + 2] = 0;
            dst[base + 3] = 0;
        }
    }
    true
}

/// Constructs a `rapier3d`-backed [`Collider3D::Heightfield`] aligned with `terrain`.
///
/// NOTE: `engine_physics` passes `DMatrix::from_row_slice(rows, columns, heights)` into
/// `rapier3d::ColliderBuilder::heightfield`. In `Parry3D` 3D heightfields, matrix row index `i`
/// advances along **Z** and column index `j` advances along **X**, centered at `(0, 0)` with
/// physical extent `(scale.x, scale.y, scale.z)`.
/// (Verified directly by `terrain_heightfield_matches_mesh_and_rapier_raycast` test!)
#[must_use]
pub fn build_heightfield_collider(terrain: &TerrainAsset) -> Collider3D {
    Collider3D::Heightfield {
        rows: terrain.rows,
        columns: terrain.columns,
        heights: terrain.heights.clone(),
        scale: Vec3::new(terrain.size[0], terrain.height_scale, terrain.size[1]),
    }
}

/// Packs a terrain layer's `[r, g, b, a]` color into a [`Vec4`].
#[inline]
#[must_use]
pub const fn layer_color_vec4(rgba: [f32; 4]) -> Vec4 {
    Vec4::new(rgba[0], rgba[1], rgba[2], rgba[3])
}
