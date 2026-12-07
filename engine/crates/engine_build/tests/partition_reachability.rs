//! A packaged partition must carry cells outside the starting camera's radius too.
use std::path::Path;

#[test]
fn partition_includes_both_sublevels_and_sidecars() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/sandbox_3d");
    let scene = "scenes/streaming.level.ron";
    let grid = "assets/world/demo.partition.ron";
    let plan = engine_build::plan(&project, &[scene.into()]).unwrap();
    assert!(plan.dependencies[scene].contains(grid));
    assert!(plan.dependencies[grid].contains(&format!("{grid}.b9meta")));
    for cell in ["west", "east"] {
        let level = format!("assets/world/{cell}.level.ron");
        assert!(plan.dependencies[grid].contains(&level));
        assert!(plan.dependencies[&level].contains(&format!("{level}.b9meta")));
    }
    let main_only = engine_build::plan(&project, &[]).unwrap();
    assert!(!main_only.dependencies.contains_key(grid));
    assert!(!main_only
        .dependencies
        .contains_key("assets/world/east.level.ron"));
}

#[test]
fn floating_origin_scene_includes_horizon_partition_far_beacon_and_script() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/sandbox_3d");
    let scene = "scenes/floating_origin.level.ron";
    let grid = "assets/world/horizon.partition.ron";
    let beacon = "assets/world/far_beacon.level.ron";
    let script = "assets/world/traveler.rhai";
    let plan = engine_build::plan(&project, &[scene.into()]).unwrap();
    assert!(plan.dependencies[scene].contains(grid));
    assert!(plan.dependencies[scene].contains(script));
    assert!(plan.dependencies[grid].contains(&format!("{grid}.b9meta")));
    assert!(plan.dependencies[grid].contains(beacon));
    assert!(plan.dependencies[beacon].contains(&format!("{beacon}.b9meta")));
    assert!(plan.dependencies[grid].contains("assets/world/east.level.ron"));
}
