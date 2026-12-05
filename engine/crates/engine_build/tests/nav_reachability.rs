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
