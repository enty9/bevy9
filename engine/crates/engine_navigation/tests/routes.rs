//! Geometry, connectivity and waypoint semantics shared by both navigation planes.

use bevy_math::{Vec2, Vec3};
use engine_assets::{TileMetadata, TilemapAsset, TilemapLayer};
use engine_navigation::{BakeError, NavMesh};

fn grid(tiles: Vec<Option<u32>>, width: u32) -> NavMesh {
    let map = TilemapAsset {
        tile_size: [2, 2],
        grid_columns: 2,
        layers: vec![TilemapLayer {
            name: "Floor".into(),
            z_offset: 1.,
            visible: true,
            height: tiles.len() as u32 / width,
            width,
            tiles,
            metadata: vec![TileMetadata {
                tile_index: 1,
                solid: true,
                tag: "wall".into(),
            }],
        }],
        ..Default::default()
    };
    NavMesh::from_tilemap(&map, 0, 1.).unwrap()
}

#[test]
fn tile_route_goes_around_the_wall_through_painted_floor() {
    let (a, b) = (Vec3::new(-2., 0., 1.), Vec3::new(2., 0., 1.));
    let mesh = grid(
        vec![
            Some(0),
            Some(0),
            Some(0),
            Some(0),
            Some(1),
            Some(0),
            Some(0),
            None,
            Some(0),
        ],
        3,
    );
    let path = mesh.find_path(a, b, 0.).unwrap();
    assert_eq!(path.first(), Some(&a));
    assert_eq!(path.last(), Some(&b));
    assert!(path.iter().any(|p| p.y >= 1.));
    for pair in path.windows(2) {
        for i in 0..=20 {
            let p = pair[0].lerp(pair[1], i as f32 / 20.);
            assert!(p.x.abs() >= 1. || p.y >= 1., "segment enters a hole: {p}");
        }
    }
    assert!(mesh.find_path(Vec3::new(0., 0., 1.), b, 0.).is_none());
    assert!(mesh.find_path(Vec3::new(0., -2., 1.), b, 0.).is_none());
    assert!(mesh.find_path(a, b + Vec3::X * 2., 1.).is_none());
}

#[test]
fn touching_at_one_corner_is_not_a_passage() {
    let mesh = grid(vec![Some(0), None, None, Some(0)], 2);
    assert!(mesh
        .find_path(Vec3::new(-1., 1., 1.), Vec3::new(1., -1., 1.), 0.)
        .is_none());
}

#[test]
fn query_selects_the_nearest_floor_and_respects_slope_and_snap_limits() {
    // Two floors above the same XZ region, plus a ramp joined to the lower floor.
    let vertices = vec![
        Vec3::ZERO,
        Vec3::Z,
        Vec3::X,
        Vec3::new(1., 0.5, 1.),
        Vec3::Y * 3.,
        Vec3::new(0., 3., 1.),
        Vec3::new(1., 3., 0.),
    ];
    let indices = [[0, 1, 2], [2, 1, 3], [4, 5, 6]];
    let mesh = NavMesh::from_geometry(vertices.clone(), &indices, 45.).unwrap();
    let start = Vec3::new(0.1, 0., 0.1);
    let goal = Vec3::new(0.9, 0.5, 0.9);
    let route = mesh.find_path(start, goal, 0.25).unwrap();
    assert!((route.last().unwrap().y - 0.4).abs() < 1e-5);
    assert!(mesh.find_path(start, goal, 0.01).is_none());
    assert!(mesh.find_path(start, start + Vec3::Y * 3., 4.).is_none());
    let flat = NavMesh::from_geometry(vertices, &indices, 20.).unwrap();
    assert!(flat.find_path(start, goal, 1.).is_none());
}

#[test]
fn invalid_indices_non_finite_vertices_and_ambiguous_edges_are_rejected() {
    let v = [Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::NEG_Y, Vec2::ONE];
    assert!(NavMesh::from_polygons(&v, &[[0, 1, 5]]).is_err());
    assert!(NavMesh::from_polygons(&[Vec2::NAN], &[]).is_err());
    assert!(matches!(
        NavMesh::from_polygons(&v, &[[0, 1, 2], [1, 0, 3], [0, 1, 4]]),
        Err(BakeError::NonManifold(0, 1))
    ));
    assert!(matches!(
        NavMesh::from_geometry(vec![Vec3::ZERO, Vec3::X, Vec3::Z], &[[0, 1, 2]], 89.),
        Err(BakeError::Empty)
    ));
}
