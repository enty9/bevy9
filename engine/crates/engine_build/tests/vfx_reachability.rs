//! Verifies Stage 10.1 `.vfx.ron` effects, particle textures, and `NormalMap2d` assets
//! participate in `engine_build` reachability while unused VFX assets are excluded.

use std::fs;

use engine_assets::load_or_create_meta;
use engine_build::plan;
use engine_protocol::VfxEffectSpec;
use engine_vfx::serialize_vfx_ron;

#[test]
fn build_plan_reaches_vfx_effect_its_texture_and_normal_map_while_skipping_unused_vfx() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("assets/vfx")).unwrap();
    fs::create_dir_all(root.join("assets/textures")).unwrap();
    fs::create_dir_all(root.join("scenes")).unwrap();

    fs::write(
        root.join("project.toml"),
        "schema_version = 1\n[project]\nname = \"VfxExport\"\nstartup_scene = \"scenes/main.level.ron\"\n[vfx]\nenabled = true\nlighting_2d = true\n",
    )
    .unwrap();

    let spark_tex_path = root.join("assets/textures/spark.png");
    let normal_tex_path = root.join("assets/textures/wall_n.png");
    fs::write(&spark_tex_path, [0u8; 8]).unwrap();
    fs::write(&normal_tex_path, [0u8; 8]).unwrap();
    let (spark_meta, _) = load_or_create_meta(&spark_tex_path).unwrap();
    let (normal_meta, _) = load_or_create_meta(&normal_tex_path).unwrap();

    let mut used_vfx = VfxEffectSpec::starter_sparks_3d();
    used_vfx.emitters[0].texture = Some(spark_meta.uuid);
    let used_vfx_path = root.join("assets/vfx/used.vfx.ron");
    fs::write(&used_vfx_path, serialize_vfx_ron(&used_vfx).unwrap()).unwrap();
    let (used_vfx_meta, _) = load_or_create_meta(&used_vfx_path).unwrap();

    let unused_vfx_path = root.join("assets/vfx/unused.vfx.ron");
    fs::write(
        &unused_vfx_path,
        serialize_vfx_ron(&VfxEffectSpec::starter_fire_3d()).unwrap(),
    )
    .unwrap();
    let _ = load_or_create_meta(&unused_vfx_path).unwrap();

    fs::write(
        root.join("scenes/main.level.ron"),
        format!(
            "(\n  effect_uuid: Some((\"{}\")),\n  texture: Some((\"{}\")),\n)",
            used_vfx_meta.uuid, normal_meta.uuid
        ),
    )
    .unwrap();

    let build_plan = plan(root, &[]).expect("build plan should succeed");
    assert!(build_plan.dependencies.contains_key("assets/vfx/used.vfx.ron"));
    assert!(build_plan
        .dependencies
        .contains_key("assets/vfx/used.vfx.ron.b9meta"));
    assert!(build_plan
        .dependencies
        .contains_key("assets/textures/spark.png"));
    assert!(build_plan
        .dependencies
        .contains_key("assets/textures/wall_n.png"));
    assert!(!build_plan
        .dependencies
        .contains_key("assets/vfx/unused.vfx.ron"));
}
