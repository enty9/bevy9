//! Performance and correctness regression tests for `engine_assets`:
//! - Persistent `asset_index.v1.ron` cache warm-reopen (zero re-hashes on aged unchanged files)
//! - Git "racy-clean" correctness on same-second/same-size mutations
//! - Incremental `AssetRegistry::rescan_paths`
//! - `ThumbnailService` revision gating and pre-populated disk cache

use std::{
    fs::{self, File},
    io::Cursor,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant, SystemTime},
};

use bevy_app::{App, Update};
use engine_assets::{poll_thumbnails_system, AssetRegistry, DdcConfig, ThumbnailService};
use engine_core::AssetUuid;
use image::{ImageFormat, Rgba, RgbaImage};

struct TempProject {
    root: PathBuf,
}

impl TempProject {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("bevy9_perf_{name}_{}", AssetUuid::new()));
        fs::create_dir_all(root.join("assets/textures")).unwrap();
        fs::create_dir_all(root.join("assets/scripts")).unwrap();
        fs::create_dir_all(root.join("assets/prefabs")).unwrap();
        fs::create_dir_all(root.join("scenes")).unwrap();
        Self { root }
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn make_png_bytes(seed: u8) -> Vec<u8> {
    let mut img = RgbaImage::new(8, 8);
    for y in 0..8 {
        for x in 0..8 {
            img.put_pixel(
                x,
                y,
                Rgba([
                    seed.wrapping_add((x * 19) as u8),
                    seed.wrapping_mul(3).wrapping_add((y * 23) as u8),
                    140u8.wrapping_add(seed),
                    255,
                ]),
            );
        }
    }
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn backdate_tree(dir: &Path, age: Duration) {
    let target = SystemTime::now() - age;
    for entry in walkdir::WalkDir::new(dir).into_iter().flatten() {
        if entry.file_type().is_file()
            && let Ok(file) = File::options().write(true).open(entry.path())
        {
            let _ = file.set_modified(target);
        }
    }
}

#[test]
fn persistent_index_cache_warm_reopen_and_racy_clean_accuracy() {
    let proj = TempProject::new("index_cache");
    let assets_dir = proj.root.join("assets");
    let scenes_dir = proj.root.join("scenes");

    // Populate 80 PNGs + 40 scripts = 120 assets.
    for i in 0..80u8 {
        fs::write(
            assets_dir.join(format!("textures/tex_{i:03}.png")),
            make_png_bytes(i),
        )
        .unwrap();
    }
    for i in 0..40u32 {
        fs::write(
            assets_dir.join(format!("scripts/behavior_{i:03}.rhai")),
            format!("fn on_update(dt) {{ let v = {i}; }}\n"),
        )
        .unwrap();
    }

    // 1. Cold scan creates `.b9meta` sidecars and index cache.
    let mut cold_reg = AssetRegistry::new(assets_dir.clone(), Some(scenes_dir.clone()));
    let cold_t0 = Instant::now();
    let cold_rep = cold_reg.scan_all().unwrap();
    let cold_elapsed = cold_t0.elapsed();
    assert_eq!(cold_rep.total_assets, 120);
    assert_eq!(cold_rep.hashed_files, 120);
    assert_eq!(cold_rep.cache_hits, 0);

    let first_tex = cold_reg.get_by_path("textures/tex_000.png").unwrap();
    fs::write(
        scenes_dir.join("main.level.ron"),
        format!("(texture: Some(\"{}\"))", first_tex.uuid),
    )
    .unwrap();
    fs::write(
        assets_dir.join("prefabs/hero.prefab.ron"),
        format!("(texture: \"{}\")", first_tex.uuid),
    )
    .unwrap();
    let with_deps = cold_reg.scan_all().unwrap();
    assert_eq!(with_deps.total_assets, 121);

    // Backdate all asset files, `.b9meta` sidecars, and scene files by 10s so they are
    // outside the 2-second Git racy-clean window, then save a fresh cache stamp.
    backdate_tree(&assets_dir, Duration::from_secs(10));
    backdate_tree(&scenes_dir, Duration::from_secs(10));
    let mut prime_reg = AssetRegistry::new(assets_dir.clone(), Some(scenes_dir.clone()));
    prime_reg.scan_all().unwrap();

    let cache_file = proj.root.join(".cache/ddc/asset_index.v1.ron");
    assert!(
        cache_file.exists(),
        "persistent asset index cache must exist at {}",
        cache_file.display()
    );

    // 2. Brand-new AssetRegistry (simulating cold process reopen): MUST hit 100% cache!
    let mut warm_reg = AssetRegistry::new(assets_dir.clone(), Some(scenes_dir.clone()));
    let warm_t0 = Instant::now();
    let warm_rep = warm_reg.scan_all().unwrap();
    let warm_elapsed = warm_t0.elapsed();

    eprintln!(
        "[perf_startup] index_cache: cold={} files in {:?}, warm={} cache_hits / {} hashed in {:?}",
        cold_rep.total_assets, cold_elapsed, warm_rep.cache_hits, warm_rep.hashed_files, warm_elapsed
    );

    assert_eq!(warm_rep.total_assets, 121);
    assert_eq!(
        warm_rep.cache_hits, 121,
        "warm reopen of aged project must achieve 100% cache hit"
    );
    assert_eq!(
        warm_rep.hashed_files, 0,
        "warm reopen must perform zero BLAKE3 hashes"
    );

    let prefab_rec = warm_reg.get_by_path("prefabs/hero.prefab.ron").unwrap();
    assert_eq!(warm_reg.dependencies_of(prefab_rec.uuid), vec![first_tex.uuid]);
    assert_eq!(warm_reg.dependents_of(first_tex.uuid), vec![prefab_rec.uuid]);
    assert!(
        warm_reg
            .shared()
            .describe_dependents(first_tex.uuid)
            .iter()
            .any(|d| d.contains("scene:main.level.ron")),
        "cached scene dependencies must survive warm reopen"
    );

    // 3. Mutate 1 file: only that 1 file re-hashes; all 120 aged siblings remain cache hits.
    let target_script = assets_dir.join("scripts/behavior_000.rhai");
    let old_hash = warm_reg
        .get_by_path("scripts/behavior_000.rhai")
        .unwrap()
        .source_hash;
    fs::write(&target_script, "fn on_update(dt) { let v = 9; }\n").unwrap();

    let mut reopen_after_edit = AssetRegistry::new(assets_dir.clone(), Some(scenes_dir.clone()));
    let edit_rep = reopen_after_edit.scan_all().unwrap();
    assert_eq!(edit_rep.hashed_files, 1);
    assert_eq!(edit_rep.cache_hits, 120);
    let new_hash = reopen_after_edit
        .get_by_path("scripts/behavior_000.rhai")
        .unwrap()
        .source_hash;
    assert_ne!(new_hash, old_hash);

    // 4. Racy-clean protection: immediately overwrite the JUST-edited file with same byte length.
    // Because mtime is within 2 seconds of cache save, it MUST re-hash and detect the mutation!
    fs::write(&target_script, "fn on_update(dt) { let v = 8; }\n").unwrap();
    let racy_rep = reopen_after_edit.scan_all().unwrap();
    assert!(
        racy_rep
            .modified_paths
            .contains(&"scripts/behavior_000.rhai".to_owned()),
        "same-second same-size mutation must never be missed by racy-clean cache"
    );
    let racy_hash = reopen_after_edit
        .get_by_path("scripts/behavior_000.rhai")
        .unwrap()
        .source_hash;
    assert_ne!(racy_hash, new_hash);
}

#[test]
fn incremental_rescan_paths_updates_only_changed_file() {
    let proj = TempProject::new("incremental_rescan");
    let assets_dir = proj.root.join("assets");
    let scenes_dir = proj.root.join("scenes");

    for i in 0..60u32 {
        fs::write(
            assets_dir.join(format!("scripts/mod_{i:03}.rhai")),
            format!("fn on_start() {{ let id = {i}; }}\n"),
        )
        .unwrap();
    }

    let mut reg = AssetRegistry::new(assets_dir.clone(), Some(scenes_dir));
    let initial = reg.scan_all().unwrap();
    assert_eq!(initial.total_assets, 60);

    let modified_path = assets_dir.join("scripts/mod_017.rhai");
    let before = reg.get_by_path("scripts/mod_017.rhai").unwrap();
    fs::write(&modified_path, "fn on_start() { let id = 9999; }\n").unwrap();

    let t0 = Instant::now();
    let inc = reg.rescan_paths(std::slice::from_ref(&modified_path)).unwrap();
    let inc_elapsed = t0.elapsed();
    eprintln!(
        "[perf_startup] rescan_paths (1 of 60 files): hashed={}, cache_hits={}, elapsed={:?}",
        inc.hashed_files, inc.cache_hits, inc_elapsed
    );

    assert_eq!(inc.total_assets, 60);
    assert_eq!(inc.hashed_files, 1);
    assert!(inc.changed);
    assert_eq!(inc.modified_paths, vec!["scripts/mod_017.rhai"]);
    let after = reg.get(before.uuid).unwrap();
    assert_ne!(after.source_hash, before.source_hash);

    // Adding a brand-new file incrementally hashes only the new file.
    let added_path = assets_dir.join("scripts/brand_new.rhai");
    fs::write(&added_path, "fn on_start() {}\n").unwrap();
    let add_rep = reg.rescan_paths(std::slice::from_ref(&added_path)).unwrap();
    assert_eq!(add_rep.total_assets, 61);
    assert_eq!(add_rep.hashed_files, 1);
    assert!(add_rep.changed);
    assert!(reg.get_by_path("scripts/brand_new.rhai").is_some());

    // Deleting a file triggers fallback full scan cleanly.
    fs::remove_file(&added_path).unwrap();
    let del_rep = reg.rescan_paths(std::slice::from_ref(&added_path)).unwrap();
    assert_eq!(del_rep.total_assets, 60);
    assert!(del_rep.changed);
    assert!(reg.get_by_path("scripts/brand_new.rhai").is_none());
}

#[test]
fn thumbnail_service_revision_gating_and_prepopulated_disk_cache() {
    let proj = TempProject::new("thumb_cache");
    let assets_dir = proj.root.join("assets");
    let ddc = DdcConfig::for_project_root(&proj.root);
    ddc.ensure_dirs().unwrap();

    for i in 0..24u8 {
        fs::write(
            assets_dir.join(format!("textures/icon_{i:02}.png")),
            make_png_bytes(i),
        )
        .unwrap();
    }

    // 1. Cold run populates `.cache/ddc/thumbnails/*.png` across the worker pool.
    let mut reg1 = AssetRegistry::new(assets_dir.clone(), None);
    reg1.scan_all().unwrap();
    let shared1 = reg1.shared();
    let mut svc1 = ThumbnailService::new(ddc.thumbnails_dir.clone(), Some(shared1.clone()));
    let cold_t0 = Instant::now();
    svc1.request_all_missing(&reg1);
    assert_eq!(svc1.queued_jobs_count(), 24);

    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        svc1.poll_completed(&mut reg1);
        let all_ready = (0..24).all(|i| {
            shared1
                .get_by_path(&format!("textures/icon_{i:02}.png"))
                .is_some_and(|r| r.has_thumbnail)
        });
        if all_ready {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let cold_thumb_elapsed = cold_t0.elapsed();

    // 2. Warm reopen with pre-populated thumbnails_dir: ZERO worker jobs queued!
    let mut reg2 = AssetRegistry::new(assets_dir, None);
    reg2.scan_all().unwrap();
    let shared2 = reg2.shared();
    let warm_t0 = Instant::now();
    let svc2 = ThumbnailService::new(ddc.thumbnails_dir.clone(), Some(shared2.clone()));
    assert!(svc2.cached_disk_files_count() >= 24);

    let mut app = App::new();
    app.insert_resource(reg2)
        .insert_resource(svc2)
        .insert_resource(ddc)
        .add_systems(Update, poll_thumbnails_system);

    app.update();
    let warm_thumb_elapsed = warm_t0.elapsed();

    eprintln!(
        "[perf_startup] thumbnails (24 PNGs): cold_pool={:?}, warm_disk_prescan={:?}",
        cold_thumb_elapsed, warm_thumb_elapsed
    );

    assert_eq!(
        app.world().resource::<ThumbnailService>().queued_jobs_count(),
        0,
        "warm reopen with pre-cached PNGs must queue zero thumbnail worker jobs"
    );
    for i in 0..24 {
        let rec = shared2
            .get_by_path(&format!("textures/icon_{i:02}.png"))
            .unwrap();
        assert!(rec.has_thumbnail, "cached icon_{i:02}.png must be marked ready");
        let url = app
            .world_mut()
            .resource_mut::<ThumbnailService>()
            .get_data_url(rec.uuid, &rec.source_hash)
            .expect("on-demand disk read must return data URL");
        assert!(url.starts_with("data:image/png;base64,"));
    }

    // 3. Revision gating: 10 idle frames must not bump revision or re-queue anything.
    let rev_before = app.world().resource::<AssetRegistry>().revision;
    for _ in 0..10 {
        app.update();
    }
    assert_eq!(app.world().resource::<AssetRegistry>().revision, rev_before);
    assert_eq!(
        app.world().resource::<ThumbnailService>().queued_jobs_count(),
        0
    );
}
