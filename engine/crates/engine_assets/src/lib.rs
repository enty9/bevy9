//! Asset management crate: UUID `.b9meta` sidecars, [`AssetRegistry`], `uuid://` source, importers, DDC, thumbnails, and file watcher.

pub mod ddc;
pub mod error;
pub mod importers;
pub mod meta;
pub mod pak;
pub mod registry;
pub mod source;
pub mod thumbnails;
pub mod tilemap;
pub mod watcher;

/// Commonly used types and helpers exported by `engine_assets`.
pub mod prelude {
    pub use crate::{
        ddc::{
            configure_asset_plugin_for_project, configure_asset_processor_ddc_log, DdcConfig,
            DEFAULT_DDC_SUBDIR,
        },
        error::AssetError,
        importers::{
            build_atlas_layout_for_uuid, load_gltf_scene_by_uuid, load_image_by_uuid,
        },
        meta::{
            compute_file_blake3, extract_uuid_references_from_text_asset, infer_asset_kind,
            inspect_gltf_sub_assets, load_or_create_meta, meta_path_for, save_meta_file,
            AssetMetaFile, CURRENT_META_VERSION, SIDECAR_EXTENSION,
        },
        registry::{AssetRegistry, ScanReport, SharedAssetRegistry},
        source::{register_uuid_asset_source, UuidAssetReader, UUID_ASSET_SOURCE},
        thumbnails::{poll_thumbnails_system, ThumbnailService, THUMBNAIL_SIZE},
        tilemap::{
            load_tilemap_from_file, save_tilemap_to_file, TileMetadata, TilemapAsset,
            TilemapAssetLoader, TilemapLayer, CURRENT_TILEMAP_VERSION,
        },
        watcher::{poll_asset_watcher_system, AssetWatcherResource},
        EngineAssetsPlugin,
    };
}

use bevy_app::{App, Plugin, Update};
use bevy_asset::{AssetApp, AssetServer};
use bevy_ecs::schedule::IntoScheduleConfigs;
use engine_core::{schedule::EngineSet, ProjectPaths};

pub use prelude::*;

/// Plugin initializing [`AssetRegistry`], asset loaders, filesystem watcher, and hot-reload polling.
#[derive(Debug, Default, Clone, Copy)]
pub struct EngineAssetsPlugin;

impl Plugin for EngineAssetsPlugin {
    fn build(&self, app: &mut App) {
        if app.world().contains_resource::<AssetServer>() {
            app.init_asset::<TilemapAsset>()
                .init_asset_loader::<TilemapAssetLoader>();
        }
        app.register_type::<TilemapAsset>()
            .register_type::<TilemapLayer>()
            .register_type::<TileMetadata>();
        let mut registry = if let Some(existing) = app.world().get_resource::<AssetRegistry>() {
            existing.clone()
        } else if let Some(shared) = app.world().get_resource::<SharedAssetRegistry>() {
            AssetRegistry::from_shared(shared.clone())
        } else if let Some(paths) = app.world().get_resource::<ProjectPaths>() {
            AssetRegistry::new(paths.assets_dir.clone(), Some(paths.scenes_dir.clone()))
        } else {
            AssetRegistry::default()
        };

        if registry.shared().is_packed() {
            // UUIDs are already mounted. No disk scanning, sidecar writes, DDC or watchers in a game.
            app.insert_resource(registry.shared())
                .insert_resource(registry);
            return;
        }

        let ddc_opt = app.world().get_resource::<DdcConfig>().cloned().or_else(|| {
            app.world()
                .get_resource::<ProjectPaths>()
                .map(|p| DdcConfig::for_project_root(&p.root_dir))
        });
        if let Some(ddc) = &ddc_opt {
            let _ = ddc.ensure_dirs();
            registry.set_index_cache_path(ddc.root_dir.join("asset_index.v1.ron"));
        }

        if let Err(err) = registry.scan_all() {
            tracing::warn!(error = %err, "initial AssetRegistry scan failed");
        }
        let shared = registry.shared();
        app.insert_resource(shared.clone());
        app.insert_resource(registry);

        if let Some(ddc) = ddc_opt {
            if !app.world().contains_resource::<ThumbnailService>() {
                app.insert_resource(ThumbnailService::new(
                    ddc.thumbnails_dir.clone(),
                    Some(shared),
                ));
            }
            app.insert_resource(ddc);
        }

        let (assets_dir, scenes_dir) = app
            .world()
            .get_resource::<ProjectPaths>()
            .map_or_else(
                || (std::path::PathBuf::from("assets"), None),
                |p| (p.assets_dir.clone(), Some(p.scenes_dir.clone())),
            );

        if assets_dir.exists() {
            match AssetWatcherResource::start(&assets_dir, scenes_dir.as_deref()) {
                Ok(watcher) => {
                    app.insert_resource(watcher);
                }
                Err(err) => {
                    tracing::warn!(
                        path = %assets_dir.display(),
                        error = %err,
                        "failed to start AssetWatcherResource"
                    );
                }
            }
        }

        app.add_systems(
            Update,
            (poll_asset_watcher_system, poll_thumbnails_system).in_set(EngineSet::EditorSync),
        );
    }
}
