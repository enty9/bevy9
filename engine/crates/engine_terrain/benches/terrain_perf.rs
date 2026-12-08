//! Performance benchmarks for Stage 10.3 Terrain meshing, incremental brush sculpting,
//! CPU raycasting, and GPU-instanced Foliage scattering.

use std::time::Instant;

use bevy_math::{ops, Vec2, Vec3};
use engine_terrain::{
    apply_terrain_brush, build_all_chunk_meshes, build_chunk_mesh, scatter_foliage_on_terrain,
    BrushFalloff, FoliageAsset, FoliageScatterParams, TerrainAsset, TerrainBrushMode,
    TerrainBrushParams,
};

fn main() {
    // 1. Full chunked mesh generation (129x129 and 257x257).
    for (grid, label) in [(129_u32, "129x129"), (257_u32, "257x257")] {
        let terrain = TerrainAsset::rolling_hills(grid, grid, [256.0, 256.0], 14.0);
        let start = Instant::now();
        let chunks = build_all_chunk_meshes(&terrain);
        let elapsed = start.elapsed();
        println!(
            "terrain_mesh_build ({label}, {} chunks): {:.2} ms",
            chunks.len(),
            elapsed.as_secs_f64() * 1000.0
        );
    }

    // 2. 100 incremental sculpt brush strokes + partial dirty chunk rebuilds on 257x257 terrain.
    let mut terrain = TerrainAsset::rolling_hills(257, 257, [256.0, 256.0], 14.0);
    let brush = TerrainBrushParams {
        mode: TerrainBrushMode::Raise,
        radius: 10.0,
        strength: 0.35,
        falloff: BrushFalloff::Smooth,
        ..Default::default()
    };
    let start = Instant::now();
    let mut rebuilt_chunks = 0usize;
    for i in 0..100_u32 {
        let angle = i as f32 * 0.25;
        let (sin_a, cos_a) = ops::sin_cos(angle);
        let center = Vec2::new(cos_a * 48.0, sin_a * 48.0);
        let res = apply_terrain_brush(&mut terrain, center, &brush, 1.0).unwrap();
        for [cr, cc] in res.dirty_chunks {
            let _mesh = build_chunk_mesh(&terrain, cr, cc);
            rebuilt_chunks += 1;
        }
    }
    let elapsed = start.elapsed();
    println!(
        "terrain_brush_100_strokes (257x257, {rebuilt_chunks} dirty chunks rebuilt): {:.2} ms ({:.3} ms/stroke)",
        elapsed.as_secs_f64() * 1000.0,
        elapsed.as_secs_f64() * 10.0
    );

    // 3. 10,000 local CPU heightfield raycasts on 257x257 terrain.
    let start = Instant::now();
    let mut hits = 0usize;
    for i in 0..10_000_u32 {
        let fx = ((i % 100) as f32 / 99.0 - 0.5) * 220.0;
        let fz = ((i / 100) as f32 / 99.0 - 0.5) * 220.0;
        let origin = Vec3::new(fx, 40.0, fz);
        let dir = Vec3::new(0.15, -1.0, -0.1).normalize();
        if terrain.raycast_local(origin, dir, 120.0).is_some() {
            hits += 1;
        }
    }
    let elapsed = start.elapsed();
    println!(
        "terrain_raycast_10k (257x257, {hits} hits): {:.2} ms ({:.2} us/ray)",
        elapsed.as_secs_f64() * 1000.0,
        elapsed.as_secs_f64() * 100.0
    );

    // 4. Deterministic spatial-hash scatter of 50,000 foliage instances.
    let mut foliage = FoliageAsset::default();
    foliage.species[0].min_spacing = 0.7;
    foliage.species[0].preferred_layer = None;
    let start = Instant::now();
    let placed = scatter_foliage_on_terrain(
        &mut foliage,
        &terrain,
        &FoliageScatterParams {
            species_index: 0,
            target_count: 50_000,
            seed: 42,
            clear_existing_species: true,
            max_total_instances: 50_000,
        },
    )
    .unwrap();
    let elapsed = start.elapsed();
    println!(
        "foliage_scatter (target 50k, placed {placed}): {:.2} ms",
        elapsed.as_secs_f64() * 1000.0
    );
}
