//! Bake and query a connected 128×128 painted tile layer without a renderer.
use bevy_math::Vec3;
use engine_assets::{TilemapAsset, TilemapLayer};
use engine_navigation::NavMesh;
use std::{hint::black_box, time::Instant};

fn main() {
    let map = TilemapAsset {
        tile_size: [1, 1],
        layers: vec![TilemapLayer {
            name: "Floor".into(),
            width: 128,
            height: 128,
            z_offset: 0.,
            visible: true,
            tiles: vec![Some(0); 128 * 128],
            metadata: vec![],
        }],
        ..Default::default()
    };
    let start = Instant::now();
    let mesh = NavMesh::from_tilemap(black_box(&map), 0, 1.).unwrap();
    println!(
        "{} triangles baked in {:?}",
        mesh.triangles().len(),
        start.elapsed()
    );
    let start = Instant::now();
    for _ in 0..10 {
        black_box(
            mesh.find_path(Vec3::new(-63.5, 62.5, 0.), Vec3::new(63.5, -62.5, 0.), 0.)
                .unwrap(),
        );
    }
    println!("10 cross-map paths in {:?}", start.elapsed());
}
