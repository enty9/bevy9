//! Export closure for the sample tile navigation surface.
use std::path::Path;

#[test]
fn nav_descriptor_keeps_its_tilemap_source_and_sidecars() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/sandbox_2d");
    let plan = engine_build::plan(&project, &["assets/navigation/ground.nav.ron".into()]).unwrap();
    let deps = &plan.dependencies["assets/navigation/ground.nav.ron"];
    assert!(deps.contains("assets/demo.tilemap.ron"));
    assert!(deps.contains("assets/navigation/ground.nav.ron.b9meta"));
    assert!(plan.dependencies.contains_key("assets/demo.tilemap.ron.b9meta"));
    assert!(!plan.dependencies.contains_key("assets/vfx/fireflies_2d.vfx.ron"));
}

#[test]
fn patrol_scene_keeps_tree_and_mesh_by_uuid() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/sandbox_3d");
    let key = "scenes/patrol.level.ron";
    let plan = engine_build::plan(&project, &[key.into()]).unwrap();
    for asset in ["assets/navigation/patrol.btree.ron", "assets/navigation/floor.nav.ron"] {
        assert!(plan.dependencies[key].contains(asset));
        assert!(plan.dependencies[asset].contains(&format!("{asset}.b9meta")));
    }
    assert!(!plan.dependencies.contains_key("assets/vfx/sparks.vfx.ron"));
}
