//! A finite, headless Bevy processor run over a private snapshot of reachable content.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use anyhow::{ensure, Context, Result};
use bevy_app::{App, TaskPoolPlugin};
use bevy_asset::{
    io::{AssetSourceBuilder, AssetSourceId},
    meta::{AssetActionMinimal, AssetMetaMinimal},
    processor::{
        AssetProcessor, FileTransactionLogFactory, LoadTransformAndSave, ProcessStatus,
        ProcessorState,
    },
    transformer::IdentityAssetTransformer,
    AssetApp, AssetMode, AssetPath, AssetPlugin,
};
use bevy_image::{CompressedImageFormats, Image, ImageLoader, ImageSaver};
use futures_lite::future::block_on;

use crate::BuildPlan;

type CookPng = LoadTransformAndSave<ImageLoader, IdentityAssetTransformer<Image>, ImageSaver>;

pub(crate) fn cook(plan: &BuildPlan, scratch: &Path) -> Result<BTreeMap<String, PathBuf>> {
    let source = scratch.join("source");
    let dest = scratch.join("processed");
    fs::create_dir(&source)?;
    fs::create_dir(&dest)?;
    let mut package = BTreeMap::new();
    let mut process = Vec::new();
    for key in plan.dependencies.keys() {
        let file = plan.root.join(key).canonicalize()?;
        ensure!(
            file.starts_with(&plan.root) && file.is_file(),
            "content moved outside project: {key}"
        );
        if key.ends_with(".b9meta") {
            package.insert(key.clone(), file);
            continue;
        }
        if let Some(owner) = key.strip_suffix(".meta") {
            let meta: AssetMetaMinimal =
                ron::de::from_bytes(&fs::read(&file)?).with_context(|| format!("reading {key}"))?;
            match meta.asset {
                AssetActionMinimal::Ignore => {
                    anyhow::bail!("reachable asset is marked Ignore: {owner}")
                }
                AssetActionMinimal::Load { .. }
                    if !owner.to_ascii_lowercase().ends_with(".png") =>
                {
                    // Raw-copy assets retain the runtime loader and its settings verbatim.
                    package.insert(key.clone(), file);
                    continue;
                }
                _ => (),
            }
        } else {
            process.push(key);
        }
        let staged = source.join(key);
        fs::create_dir_all(staged.parent().context("invalid content key")?)?;
        fs::copy(&file, staged).with_context(|| format!("staging {key}"))?;
    }

    let mut app = App::new();
    let src = source.to_str().context("non-UTF8 cooking path")?;
    let dst = dest.to_str().context("non-UTF8 cooking path")?;
    let mut builder = AssetSourceBuilder::platform_default(src, Some(dst));
    // AssetProcessor always requests source watchers, even when not watching processed files.
    builder.watcher = None;
    builder.watch_warning = None;
    app.register_asset_source(AssetSourceId::Default, builder);
    app.add_plugins((
        TaskPoolPlugin::default(),
        AssetPlugin {
            mode: AssetMode::Processed,
            use_asset_processor_override: Some(true),
            watch_for_changes_override: Some(false),
            ..Default::default()
        },
    ))
    .init_asset::<Image>()
    .register_asset_loader(ImageLoader::new(CompressedImageFormats::NONE));
    let processor = app.world().resource::<AssetProcessor>().clone();
    processor
        .data()
        .set_log_factory(Box::new(FileTransactionLogFactory {
            file_path: scratch.join("transactions.log"),
        }))?;
    processor.register_processor::<CookPng>(ImageSaver.into());
    for key in &process {
        if key.to_ascii_lowercase().ends_with(".png")
            && let Some(ext) = AssetPath::from(PathBuf::from(*key)).get_full_extension()
        {
            processor.set_default_processor::<CookPng>(ext);
        }
    }
    app.finish();
    app.cleanup();
    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        app.update();
        if block_on(processor.get_state()) == ProcessorState::Finished {
            break;
        }
        ensure!(
            Instant::now() < deadline,
            "timed out waiting for the asset processor"
        );
        thread::sleep(Duration::from_millis(2));
    }
    for key in process {
        let status = block_on(
            processor
                .data()
                .wait_until_processed(AssetPath::from(PathBuf::from(key))),
        );
        ensure!(
            status == ProcessStatus::Processed && dest.join(key).is_file(),
            "cooking failed for {key} ({status:?})"
        );
        package.insert(key.clone(), dest.join(key));
        let meta_key = format!("{key}.meta");
        if package.contains_key(&meta_key) {
            continue;
        }
        let meta_file = dest.join(&meta_key);
        let meta: AssetMetaMinimal = ron::de::from_bytes(&fs::read(&meta_file)?)?;
        // Unknown extensions are copied by Bevy, with an internal Ignore marker. Do not
        // ship that marker: the player's input, tilemap etc. loaders must see these files.
        if matches!(meta.asset, AssetActionMinimal::Load { .. }) {
            package.insert(meta_key, meta_file);
        }
    }
    Ok(package)
}
