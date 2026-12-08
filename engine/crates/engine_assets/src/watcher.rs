//! Debounced filesystem watcher (`notify`) syncing [`AssetRegistry`] and triggering live Bevy hot-reload.

use core::time::Duration;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    time::Instant,
};

use bevy_asset::AssetServer;
use bevy_ecs::{
    resource::Resource,
    system::{Res, ResMut},
};
use crossbeam_channel::{unbounded, Receiver};
use notify::{event::ModifyKind, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::{meta::is_ignored_file, registry::AssetRegistry};

const RESCAN_DEBOUNCE: Duration = Duration::from_millis(150);
const MAX_INCREMENTAL_PATHS: usize = 32;

#[derive(Debug)]
enum WatchNotification {
    Paths(Vec<PathBuf>),
    FullRescan,
}

/// ECS resource holding a live OS file-watcher monitoring the project `assets/` and `scenes/` directories.
#[derive(Resource)]
pub struct AssetWatcherResource {
    _watcher: RecommendedWatcher,
    rx: Receiver<WatchNotification>,
    pending_rescan_at: Option<Instant>,
    pending_paths: HashSet<PathBuf>,
    needs_full_rescan: bool,
}

impl AssetWatcherResource {
    /// Starts watching `assets_dir` (and optional `scenes_dir`) recursively for non-sidecar changes.
    pub fn start(assets_dir: &Path, scenes_dir: Option<&Path>) -> Result<Self, notify::Error> {
        let (tx, rx) = unbounded();
        let mut watcher = notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
            let Ok(event) = res else {
                return;
            };
            if matches!(event.kind, EventKind::Access(_)) {
                return;
            }
            let relevant: Vec<PathBuf> = event
                .paths
                .into_iter()
                .filter(|p| !is_ignored_file(p))
                .collect();
            if relevant.is_empty() {
                return;
            }
            let requires_full = matches!(
                event.kind,
                EventKind::Remove(_)
                    | EventKind::Modify(ModifyKind::Name(_))
                    | EventKind::Other
                    | EventKind::Any
            ) || relevant.iter().any(|p| p.is_dir() || !p.exists());
            if requires_full {
                let _ = tx.send(WatchNotification::FullRescan);
            } else {
                let _ = tx.send(WatchNotification::Paths(relevant));
            }
        })?;

        if assets_dir.exists() {
            watcher.watch(assets_dir, RecursiveMode::Recursive)?;
        }
        if let Some(scenes) = scenes_dir
            && scenes.exists()
        {
            watcher.watch(scenes, RecursiveMode::Recursive)?;
        }

        Ok(Self {
            _watcher: watcher,
            rx,
            pending_rescan_at: None,
            pending_paths: HashSet::new(),
            needs_full_rescan: false,
        })
    }
}

/// Polls filesystem notifications with debouncing, rescans [`AssetRegistry`], and reloads modified assets in [`AssetServer`].
pub fn poll_asset_watcher_system(
    mut watcher: Option<ResMut<AssetWatcherResource>>,
    mut registry: Option<ResMut<AssetRegistry>>,
    asset_server: Option<Res<AssetServer>>,
) {
    let (Some(watcher), Some(registry)) = (watcher.as_deref_mut(), registry.as_deref_mut()) else {
        return;
    };

    let mut received = false;
    while let Ok(notification) = watcher.rx.try_recv() {
        received = true;
        match notification {
            WatchNotification::FullRescan => {
                watcher.needs_full_rescan = true;
                watcher.pending_paths.clear();
            }
            WatchNotification::Paths(paths) => {
                if !watcher.needs_full_rescan {
                    for path in paths {
                        watcher.pending_paths.insert(path);
                        if watcher.pending_paths.len() > MAX_INCREMENTAL_PATHS {
                            watcher.needs_full_rescan = true;
                            watcher.pending_paths.clear();
                            break;
                        }
                    }
                }
            }
        }
    }
    if received {
        watcher.pending_rescan_at = Some(Instant::now() + RESCAN_DEBOUNCE);
        return;
    }

    let Some(deadline) = watcher.pending_rescan_at else {
        return;
    };
    if Instant::now() < deadline {
        return;
    }
    watcher.pending_rescan_at = None;
    let full = watcher.needs_full_rescan;
    watcher.needs_full_rescan = false;
    let changed_paths: Vec<PathBuf> = watcher.pending_paths.drain().collect();

    let scan_result = if full || changed_paths.is_empty() {
        registry.scan_all()
    } else {
        registry.rescan_paths(&changed_paths)
    };

    match scan_result {
        Ok(report) => {
            if !report.modified_paths.is_empty()
                && let Some(server) = asset_server.as_deref()
            {
                for rel_path in &report.modified_paths {
                    server.reload(rel_path.clone());
                }
            }
            if report.changed {
                tracing::debug!(
                    assets = report.total_assets,
                    modified = report.modified_paths.len(),
                    incremental = !full && !changed_paths.is_empty(),
                    "AssetRegistry rescan complete"
                );
            }
        }
        Err(err) => {
            tracing::warn!(error = %err, "AssetRegistry filesystem watcher rescan failed");
        }
    }
}
