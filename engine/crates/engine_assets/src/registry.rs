//! Project asset index (`AssetRegistry`) with UUID resolution, dependency graphs, and safe refactoring.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs,
    path::{Component, Path, PathBuf},
    sync::{Arc, RwLock},
    time::{SystemTime, UNIX_EPOCH},
};

use bevy_ecs::resource::Resource;
use engine_core::AssetUuid;
use engine_protocol::{
    AssetFolderEntry, AssetImportSettings, AssetKind, AssetListParams, AssetRecord,
    AssetRegistrySnapshot, GltfImportSettings, ImageImportSettings, SubAssetInfo,
    TilemapImportSettings,
};
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

mod packed;
mod tilemaps;

use crate::{
    ddc::DEFAULT_DDC_SUBDIR,
    error::AssetError,
    meta::{
        extract_all_uuid_references_from_text_asset, inspect_gltf_sub_assets, is_ignored_file,
        load_or_create_meta, meta_path_for, save_meta_file, vscript_graph_path_for, AssetMetaFile,
        CURRENT_META_VERSION,
    },
};

const ASSET_INDEX_CACHE_VERSION: u32 = 1;
const ASSET_INDEX_CACHE_FILENAME: &str = "asset_index.v1.ron";
const RACY_CLEAN_WINDOW_NS: u64 = 2_000_000_000;
const MAX_INCREMENTAL_RESCAN_PATHS: usize = 32;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct AssetIndexCache {
    schema_version: u32,
    saved_at_unix_secs: u64,
    #[serde(default)]
    saved_at_unix_ns: u64,
    #[serde(default)]
    assets: HashMap<String, CachedAssetEntry>,
    #[serde(default)]
    scenes: HashMap<String, CachedSceneRefs>,
}

impl AssetIndexCache {
    const fn effective_saved_at_ns(&self) -> u64 {
        if self.saved_at_unix_ns > 0 {
            self.saved_at_unix_ns
        } else {
            self.saved_at_unix_secs.saturating_mul(1_000_000_000)
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedAssetEntry {
    file_size: u64,
    modified_ns: u64,
    meta_file_size: u64,
    meta_modified_ns: u64,
    meta: AssetMetaFile,
    #[serde(default)]
    sub_assets: Vec<SubAssetInfo>,
    #[serde(default)]
    scanned_text_deps: Vec<AssetUuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedSceneRefs {
    file_size: u64,
    modified_ns: u64,
    #[serde(default)]
    referenced_uuids: Vec<AssetUuid>,
}

#[derive(Debug, Default)]
struct AssetRegistryInner {
    assets_dir: PathBuf,
    scenes_dir: Option<PathBuf>,
    index_cache_path: Option<PathBuf>,
    index_cache: Option<AssetIndexCache>,
    folders: BTreeSet<String>,
    by_uuid: HashMap<AssetUuid, AssetRecord>,
    by_path: HashMap<String, AssetUuid>,
    dependents_by_uuid: HashMap<AssetUuid, BTreeSet<AssetUuid>>,
    external_dependents_by_uuid: HashMap<AssetUuid, Vec<String>>,
    cached_thumbnails: HashSet<AssetUuid>,
}

/// Thread-safe handle to the indexed project [`AssetRegistry`] state (used by `uuid://` reader & settings closures).
#[derive(Resource, Clone, Default, Debug)]
pub struct SharedAssetRegistry {
    inner: Arc<RwLock<AssetRegistryInner>>,
    packed: Option<Arc<packed::PackedStore>>,
}

impl SharedAssetRegistry {
    /// Creates a new shared registry pointing at `assets_dir` and optional `scenes_dir`.
    #[must_use]
    pub fn new(assets_dir: PathBuf, scenes_dir: Option<PathBuf>) -> Self {
        let index_cache_path = derive_default_index_cache_path(&assets_dir);
        Self {
            packed: None,
            inner: Arc::new(RwLock::new(AssetRegistryInner {
                assets_dir,
                scenes_dir,
                index_cache_path,
                ..Default::default()
            })),
        }
    }

    /// Returns the configured project `assets/` directory.
    #[must_use]
    pub fn assets_dir(&self) -> PathBuf {
        self.inner
            .read()
            .map_or_else(|_| PathBuf::from("assets"), |g| g.assets_dir.clone())
    }

    /// Resolves `uuid` to its normalized relative path inside `assets/`, if indexed.
    #[must_use]
    pub fn resolve_path(&self, uuid: AssetUuid) -> Option<String> {
        let guard = self.inner.read().ok()?;
        guard.by_uuid.get(&uuid).map(|r| r.relative_path.clone())
    }

    /// Resolves `uuid` to an absolute filesystem path on disk, if indexed.
    #[must_use]
    pub fn resolve_abs_path(&self, uuid: AssetUuid) -> Option<PathBuf> {
        let guard = self.inner.read().ok()?;
        let rec = guard.by_uuid.get(&uuid)?;
        if let Some(store) = &self.packed {
            let key = store.asset_key(&rec.relative_path);
            drop(guard);
            return store.materialize(&key)
                .inspect_err(|err| tracing::error!(%key, %err, "reading packed asset"))
                .ok();
        }
        Some(guard.assets_dir.join(Path::new(&rec.relative_path)))
    }

    /// Looks up a cloned [`AssetRecord`] by [`AssetUuid`].
    #[must_use]
    pub fn get(&self, uuid: AssetUuid) -> Option<AssetRecord> {
        self.inner.read().ok()?.by_uuid.get(&uuid).cloned()
    }

    /// Looks up a cloned [`AssetRecord`] by normalized relative path inside `assets/`.
    #[must_use]
    pub fn get_by_path(&self, relative_path: &str) -> Option<AssetRecord> {
        let normalized = relative_path.replace('\\', "/");
        let guard = self.inner.read().ok()?;
        let &uuid = guard.by_path.get(&normalized)?;
        guard.by_uuid.get(&uuid).cloned()
    }

    /// Returns image import settings stored for `uuid`, if it is an [`AssetKind::Image`].
    #[must_use]
    pub fn image_settings(&self, uuid: AssetUuid) -> Option<ImageImportSettings> {
        let rec = self.get(uuid)?;
        match rec.import_settings {
            AssetImportSettings::Image(settings) => Some(settings),
            _ => None,
        }
    }

    /// Returns glTF import settings stored for `uuid`, if it is an [`AssetKind::GltfModel`].
    #[must_use]
    pub fn gltf_settings(&self, uuid: AssetUuid) -> Option<GltfImportSettings> {
        let rec = self.get(uuid)?;
        match rec.import_settings {
            AssetImportSettings::Gltf(settings) => Some(settings),
            _ => None,
        }
    }

    /// Returns tilemap import settings stored for `uuid`, if it is an [`AssetKind::Tilemap`].
    #[must_use]
    pub fn tilemap_settings(&self, uuid: AssetUuid) -> Option<TilemapImportSettings> {
        let rec = self.get(uuid)?;
        match rec.import_settings {
            AssetImportSettings::Tilemap(settings) => Some(settings),
            _ => None,
        }
    }

    /// Marks `uuid` as having a cached thumbnail on disk.
    pub fn set_has_thumbnail(&self, uuid: AssetUuid, has_thumbnail: bool) {
        if let Ok(mut guard) = self.inner.write() {
            if has_thumbnail {
                guard.cached_thumbnails.insert(uuid);
            } else {
                guard.cached_thumbnails.remove(&uuid);
            }
            if let Some(record) = guard.by_uuid.get_mut(&uuid) {
                record.has_thumbnail = has_thumbnail;
            }
        }
    }

    /// Marks every UUID in `uuids` as having a cached thumbnail on disk under a single write lock.
    ///
    /// Returns the number of assets newly transitioned from `has_thumbnail == false` to `true`.
    pub fn set_has_thumbnails_batch(&self, uuids: &[AssetUuid]) -> usize {
        if uuids.is_empty() {
            return 0;
        }
        let Ok(mut guard) = self.inner.write() else {
            return 0;
        };
        let mut newly_marked = 0usize;
        for &uuid in uuids {
            guard.cached_thumbnails.insert(uuid);
            if let Some(record) = guard.by_uuid.get_mut(&uuid)
                && !record.has_thumbnail
            {
                record.has_thumbnail = true;
                newly_marked += 1;
            }
        }
        newly_marked
    }

    /// Invokes `f` for every indexed [`AssetRecord`] and its resolved absolute path under a single read lock.
    pub fn for_each_asset(&self, mut f: impl FnMut(&AssetRecord, PathBuf)) {
        if self.packed.is_some() {
            let items: Vec<(AssetRecord, AssetUuid)> = match self.inner.read() {
                Ok(guard) => guard
                    .by_uuid
                    .values()
                    .map(|rec| (rec.clone(), rec.uuid))
                    .collect(),
                Err(_) => return,
            };
            for (rec, uuid) in items {
                if let Some(abs) = self.resolve_abs_path(uuid) {
                    f(&rec, abs);
                }
            }
            return;
        }
        if let Ok(guard) = self.inner.read() {
            for rec in guard.by_uuid.values() {
                let abs = guard.assets_dir.join(Path::new(&rec.relative_path));
                f(rec, abs);
            }
        }
    }

    /// Returns reverse dependents (asset UUIDs + scene descriptions) referencing `uuid`.
    #[must_use]
    pub fn describe_dependents(&self, uuid: AssetUuid) -> Vec<String> {
        let Ok(guard) = self.inner.read() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if let Some(asset_deps) = guard.dependents_by_uuid.get(&uuid) {
            for dep_uuid in asset_deps {
                if let Some(rec) = guard.by_uuid.get(dep_uuid) {
                    out.push(format!("{} ({})", rec.relative_path, dep_uuid));
                } else {
                    out.push(dep_uuid.to_string());
                }
            }
        }
        if let Some(ext) = guard.external_dependents_by_uuid.get(&uuid) {
            out.extend(ext.iter().cloned());
        }
        out
    }
}

/// Result summary produced when scanning the workspace asset folder.
#[derive(Debug, Clone, Default)]
pub struct ScanReport {
    /// Number of indexed assets after scan.
    pub total_assets: usize,
    /// Relative paths of existing assets whose content hash changed since the previous scan.
    pub modified_paths: Vec<String>,
    /// Whether any asset was added, removed, or modified compared to the previous index state.
    pub changed: bool,
    /// Number of assets served directly from the persistent index cache without hashing or sidecar I/O.
    pub cache_hits: usize,
    /// Number of assets hashed/re-indexed from disk during this scan.
    pub hashed_files: usize,
}

/// ECS resource maintaining the active project asset index, sidecars, dependencies, and change notifications.
#[derive(Resource, Clone, Debug)]
pub struct AssetRegistry {
    shared: SharedAssetRegistry,
    /// Monotonically incremented whenever the asset index or thumbnail readiness changes.
    pub revision: u64,
    /// Set `true` when connected UI clients need an `AssetsChanged` IPC notification.
    pub dirty: bool,
    /// Assets moved or renamed since last scene re-hydration flush.
    pub relocated_uuids: Vec<AssetUuid>,
    /// Assets whose source bytes or import settings changed and should re-hydrate live components.
    pub reimport_uuids: Vec<AssetUuid>,
}

impl Default for AssetRegistry {
    fn default() -> Self {
        Self::from_shared(SharedAssetRegistry::new(PathBuf::from("assets"), None))
    }
}

impl AssetRegistry {
    /// Creates an [`AssetRegistry`] rooted at `assets_dir` with optional `scenes_dir` dependency scanning.
    #[must_use]
    pub fn new(assets_dir: PathBuf, scenes_dir: Option<PathBuf>) -> Self {
        Self::from_shared(SharedAssetRegistry::new(assets_dir, scenes_dir))
    }

    /// Wraps an already created [`SharedAssetRegistry`] handle.
    #[must_use]
    pub fn from_shared(shared: SharedAssetRegistry) -> Self {
        Self {
            shared,
            revision: 0,
            dirty: false,
            relocated_uuids: Vec::new(),
            reimport_uuids: Vec::new(),
        }
    }

    /// Returns a thread-safe cloneable handle to the underlying shared registry store.
    #[must_use]
    pub fn shared(&self) -> SharedAssetRegistry {
        self.shared.clone()
    }

    /// Returns the root `assets/` path monitored by this registry.
    #[must_use]
    pub fn assets_dir(&self) -> PathBuf {
        self.shared.assets_dir()
    }

    /// Overrides the persistent asset index cache file path (`asset_index.v1.ron`).
    pub fn set_index_cache_path(&mut self, path: PathBuf) {
        if let Ok(mut guard) = self.shared.inner.write() {
            guard.index_cache_path = Some(path);
        }
    }

    /// Returns the configured persistent asset index cache file path, if any.
    #[must_use]
    pub fn index_cache_path(&self) -> Option<PathBuf> {
        self.shared
            .inner
            .read()
            .ok()
            .and_then(|g| g.index_cache_path.clone())
    }

    /// Invokes `f` for every indexed [`AssetRecord`] and its resolved absolute path under a single read lock.
    pub fn for_each_asset(&self, f: impl FnMut(&AssetRecord, PathBuf)) {
        self.shared.for_each_asset(f);
    }

    /// Resolves `uuid` to a relative asset path inside `assets/`.
    #[must_use]
    pub fn resolve_path(&self, uuid: AssetUuid) -> Option<String> {
        self.shared.resolve_path(uuid)
    }

    /// Resolves `uuid` to an absolute path on disk.
    #[must_use]
    pub fn resolve_abs_path(&self, uuid: AssetUuid) -> Option<PathBuf> {
        self.shared.resolve_abs_path(uuid)
    }

    /// Looks up an indexed asset record by [`AssetUuid`].
    #[must_use]
    pub fn get(&self, uuid: AssetUuid) -> Option<AssetRecord> {
        self.shared.get(uuid)
    }

    /// Looks up an indexed asset record by relative path inside `assets/`.
    #[must_use]
    pub fn get_by_path(&self, relative_path: &str) -> Option<AssetRecord> {
        self.shared.get_by_path(relative_path)
    }

    /// Returns image import settings for `uuid`, if available.
    #[must_use]
    pub fn image_settings(&self, uuid: AssetUuid) -> Option<ImageImportSettings> {
        self.shared.image_settings(uuid)
    }

    /// Returns glTF import settings for `uuid`, if available.
    #[must_use]
    pub fn gltf_settings(&self, uuid: AssetUuid) -> Option<GltfImportSettings> {
        self.shared.gltf_settings(uuid)
    }

    /// Returns outgoing UUID dependencies for `uuid`.
    #[must_use]
    pub fn dependencies_of(&self, uuid: AssetUuid) -> Vec<AssetUuid> {
        self.shared
            .get(uuid)
            .map(|rec| rec.dependencies)
            .unwrap_or_default()
    }

    /// Returns reverse UUID dependents inside `assets/` for `uuid`.
    #[must_use]
    pub fn dependents_of(&self, uuid: AssetUuid) -> Vec<AssetUuid> {
        self.shared
            .get(uuid)
            .map(|rec| rec.dependents)
            .unwrap_or_default()
    }

    /// Marks thumbnail availability for `uuid` and bumps registry revision when newly ready.
    pub fn mark_thumbnail_ready(&mut self, uuid: AssetUuid) {
        let already = self
            .shared
            .get(uuid)
            .is_some_and(|rec| rec.has_thumbnail);
        self.shared.set_has_thumbnail(uuid, true);
        if !already {
            self.bump_dirty();
        }
    }

    /// Performs a full recursive scan of `assets/` (and optional `scenes_dir`), syncing `.b9meta` sidecars and dependency graphs.
    pub fn scan_all(&mut self) -> Result<ScanReport, AssetError> {
        if self.shared.is_packed() {
            return Err(AssetError::InvalidData("cannot scan a mounted package".into()));
        }
        let (
            assets_dir,
            scenes_dir,
            cache_path,
            in_memory_cache,
            previous_hashes,
            previous_keys,
            existing_thumbnails,
        ) = {
            let guard = self
                .shared
                .inner
                .read()
                .map_err(|_| AssetError::InvalidData("AssetRegistry lock poisoned".to_owned()))?;
            let hashes: HashMap<AssetUuid, String> = guard
                .by_uuid
                .iter()
                .map(|(&u, r)| (u, r.source_hash.clone()))
                .collect();
            let keys: HashMap<AssetUuid, String> = guard
                .by_uuid
                .iter()
                .map(|(&u, r)| (u, r.relative_path.clone()))
                .collect();
            (
                guard.assets_dir.clone(),
                guard.scenes_dir.clone(),
                guard.index_cache_path.clone(),
                guard.index_cache.clone(),
                hashes,
                keys,
                guard.cached_thumbnails.clone(),
            )
        };

        fs::create_dir_all(&assets_dir).map_err(|source| AssetError::Io {
            path: assets_dir.clone(),
            source,
        })?;

        let (loaded_from_disk, prev_cache) = match in_memory_cache {
            Some(mem) => (true, mem),
            None => match cache_path.as_deref().and_then(load_index_cache) {
                Some(disk) => (true, disk),
                None => (false, AssetIndexCache::default()),
            },
        };
        let prev_saved_at_ns = prev_cache.effective_saved_at_ns();
        let prev_cache_assets_len = prev_cache.assets.len();
        let prev_cache_scenes_len = prev_cache.scenes.len();
        let (_, scan_start_ns) = now_unix_ns();

        let mut folders = BTreeSet::new();
        let mut discovered_assets: Vec<(String, PathBuf)> = Vec::new();

        for entry in WalkDir::new(&assets_dir)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| !should_skip_walk_entry(e.path(), &assets_dir))
            .flatten()
        {
            let path = entry.path();
            if path == assets_dir {
                continue;
            }
            let Ok(rel) = path.strip_prefix(&assets_dir) else {
                continue;
            };
            let rel_norm = normalize_rel_path(rel);
            if rel_norm.is_empty() {
                continue;
            }

            if entry.file_type().is_dir() {
                folders.insert(rel_norm);
                continue;
            }
            if !entry.file_type().is_file() || is_ignored_file(path) {
                continue;
            }
            discovered_assets.push((rel_norm, path.to_path_buf()));
        }
        discovered_assets.sort_by(|a, b| a.0.cmp(&b.0));

        let mut resolved_entries: HashMap<String, CachedAssetEntry> =
            HashMap::with_capacity(discovered_assets.len());
        let mut dirty_assets: Vec<(String, PathBuf)> = Vec::new();
        let mut cache_hits = 0usize;

        for (rel_norm, abs_path) in discovered_assets {
            let fs_meta = fs::metadata(&abs_path).map_err(|source| AssetError::Io {
                path: abs_path.clone(),
                source,
            })?;
            let file_size = fs_meta.len();
            let modified_ns = file_mtime_ns(&fs_meta);

            if let Some(cached) = prev_cache.assets.get(&rel_norm)
                && cached.file_size == file_size
                && cached.modified_ns == modified_ns
                && is_mtime_racy_clean_safe(modified_ns, prev_saved_at_ns, scan_start_ns)
                && let Ok(meta_fs) = fs::metadata(meta_path_for(&abs_path))
                && meta_fs.len() == cached.meta_file_size
                && file_mtime_ns(&meta_fs) == cached.meta_modified_ns
                && is_mtime_racy_clean_safe(
                    cached.meta_modified_ns,
                    prev_saved_at_ns,
                    scan_start_ns,
                )
            {
                resolved_entries.insert(rel_norm, cached.clone());
                cache_hits += 1;
            } else {
                dirty_assets.push((rel_norm, abs_path));
            }
        }

        let hashed_files = dirty_assets.len();
        let inspected_dirty = inspect_dirty_assets_parallel(dirty_assets)?;
        for (rel_norm, entry) in inspected_dirty {
            resolved_entries.insert(rel_norm, entry);
        }

        let mut by_uuid = HashMap::with_capacity(resolved_entries.len());
        let mut by_path = HashMap::with_capacity(resolved_entries.len());
        let mut modified_paths = Vec::new();
        let mut modified_uuids = Vec::new();

        for (rel_norm, entry) in &resolved_entries {
            let name = Path::new(rel_norm)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| rel_norm.clone());

            let hash_changed = previous_hashes
                .get(&entry.meta.uuid)
                .is_some_and(|prev| prev != &entry.meta.source_hash);
            if hash_changed {
                modified_paths.push(rel_norm.clone());
                modified_uuids.push(entry.meta.uuid);
            }

            let has_thumbnail = existing_thumbnails.contains(&entry.meta.uuid) && !hash_changed;
            let modified_ms = entry.modified_ns / 1_000_000;

            let record = AssetRecord {
                uuid: entry.meta.uuid,
                relative_path: rel_norm.clone(),
                name,
                kind: entry.meta.kind,
                file_size: entry.file_size,
                modified_ms,
                source_hash: entry.meta.source_hash.clone(),
                tags: entry.meta.tags.clone(),
                dependencies: entry.meta.dependencies.clone(),
                dependents: Vec::new(),
                sub_assets: entry.sub_assets.clone(),
                import_settings: entry.meta.import_settings.clone(),
                has_thumbnail,
            };

            by_path.insert(rel_norm.clone(), entry.meta.uuid);
            by_uuid.insert(entry.meta.uuid, record);
        }

        // Scan external scenes_dir with persistent mtime/size cache + parallel dirty reads.
        let mut resolved_scenes: HashMap<String, CachedSceneRefs> = HashMap::new();
        let mut dirty_scenes: Vec<(String, PathBuf)> = Vec::new();

        if let Some(scenes_root) = scenes_dir.as_ref()
            && scenes_root.exists()
        {
            for entry in WalkDir::new(scenes_root)
                .follow_links(false)
                .into_iter()
                .flatten()
            {
                let path = entry.path();
                if !entry.file_type().is_file() || is_ignored_file(path) {
                    continue;
                }
                let label = path
                    .strip_prefix(scenes_root)
                    .map(normalize_rel_path)
                    .unwrap_or_else(|_| path.display().to_string());
                let Ok(fs_meta) = fs::metadata(path) else {
                    continue;
                };
                let file_size = fs_meta.len();
                let modified_ns = file_mtime_ns(&fs_meta);

                if let Some(cached) = prev_cache.scenes.get(&label)
                    && cached.file_size == file_size
                    && cached.modified_ns == modified_ns
                    && is_mtime_racy_clean_safe(modified_ns, prev_saved_at_ns, scan_start_ns)
                {
                    resolved_scenes.insert(label, cached.clone());
                } else {
                    dirty_scenes.push((label, path.to_path_buf()));
                }
            }
        }

        let dirty_scenes_count = dirty_scenes.len();
        for (label, refs) in inspect_dirty_scenes_parallel(dirty_scenes) {
            resolved_scenes.insert(label, refs);
        }

        let (dependents_by_uuid, external_dependents_by_uuid) =
            rebuild_dependency_graphs(&mut by_uuid, &resolved_entries, &resolved_scenes);

        let current_keys: HashMap<AssetUuid, String> = by_uuid
            .iter()
            .map(|(&u, r)| (u, r.relative_path.clone()))
            .collect();
        let current_hashes: HashMap<AssetUuid, String> = by_uuid
            .iter()
            .map(|(&u, r)| (u, r.source_hash.clone()))
            .collect();
        let changed = previous_keys != current_keys || previous_hashes != current_hashes;
        let total_assets = by_uuid.len();

        let (saved_at_unix_secs, saved_at_unix_ns) = now_unix_ns();
        let need_persist = !loaded_from_disk
            || hashed_files > 0
            || dirty_scenes_count > 0
            || changed
            || resolved_entries.len() != prev_cache_assets_len
            || resolved_scenes.len() != prev_cache_scenes_len;

        let next_cache = AssetIndexCache {
            schema_version: ASSET_INDEX_CACHE_VERSION,
            saved_at_unix_secs: if need_persist {
                saved_at_unix_secs
            } else {
                prev_cache.saved_at_unix_secs
            },
            saved_at_unix_ns: if need_persist {
                saved_at_unix_ns
            } else {
                prev_saved_at_ns
            },
            assets: resolved_entries,
            scenes: resolved_scenes,
        };

        if need_persist && let Some(ref path) = cache_path {
            save_index_cache(path, &next_cache);
        }

        {
            let mut guard = self
                .shared
                .inner
                .write()
                .map_err(|_| AssetError::InvalidData("AssetRegistry lock poisoned".to_owned()))?;
            guard.folders = folders;
            guard.by_uuid = by_uuid;
            guard.by_path = by_path;
            guard.dependents_by_uuid = dependents_by_uuid;
            guard.external_dependents_by_uuid = external_dependents_by_uuid;
            guard.index_cache = Some(next_cache);
            for uuid in &modified_uuids {
                guard.cached_thumbnails.remove(uuid);
            }
        }

        for uuid in modified_uuids {
            if !self.reimport_uuids.contains(&uuid) {
                self.reimport_uuids.push(uuid);
            }
        }
        if changed {
            self.bump_dirty();
        }

        Ok(ScanReport {
            total_assets,
            modified_paths,
            changed,
            cache_hits,
            hashed_files,
        })
    }

    /// Incrementally rescans a bounded list of modified or newly created file paths without walking
    /// or hashing untouched project assets.
    ///
    /// Automatically falls back to [`Self::scan_all`] when `paths` exceeds 32 entries, contains
    /// directories, deleted files, UUID relocations, or when no initial scan has been performed yet.
    pub fn rescan_paths(&mut self, paths: &[PathBuf]) -> Result<ScanReport, AssetError> {
        if self.shared.is_packed() {
            return Err(AssetError::InvalidData("cannot scan a mounted package".into()));
        }
        if paths.is_empty() {
            let total_assets = self
                .shared
                .inner
                .read()
                .map_or(0, |guard| guard.by_uuid.len());
            return Ok(ScanReport {
                total_assets,
                modified_paths: Vec::new(),
                changed: false,
                cache_hits: total_assets,
                hashed_files: 0,
            });
        }
        if paths.len() > MAX_INCREMENTAL_RESCAN_PATHS {
            return self.scan_all();
        }

        let (assets_dir, scenes_dir, cache_path, has_cache) = {
            let guard = self
                .shared
                .inner
                .read()
                .map_err(|_| AssetError::InvalidData("AssetRegistry lock poisoned".to_owned()))?;
            (
                guard.assets_dir.clone(),
                guard.scenes_dir.clone(),
                guard.index_cache_path.clone(),
                guard.index_cache.is_some(),
            )
        };
        if !has_cache {
            return self.scan_all();
        }

        let canonical_assets = fs::canonicalize(&assets_dir).ok();
        let canonical_scenes = scenes_dir
            .as_ref()
            .and_then(|dir| fs::canonicalize(dir).ok());

        let mut asset_targets: HashMap<String, PathBuf> = HashMap::new();
        let mut scene_targets: HashMap<String, PathBuf> = HashMap::new();

        for raw_path in paths {
            if let Some(rel) = strip_under_root(raw_path, &assets_dir, canonical_assets.as_deref())
            {
                let rel_norm = normalize_rel_path(&rel);
                if rel_norm.is_empty() || should_skip_walk_entry(raw_path, &assets_dir) {
                    continue;
                }
                if !raw_path.exists() || raw_path.is_dir() {
                    return self.scan_all();
                }
                if is_ignored_file(raw_path) || !raw_path.is_file() {
                    continue;
                }
                asset_targets.insert(rel_norm, assets_dir.join(&rel));
            } else if let Some(scenes_root) = scenes_dir.as_ref()
                && let Some(rel) =
                    strip_under_root(raw_path, scenes_root, canonical_scenes.as_deref())
            {
                let label = normalize_rel_path(&rel);
                if label.is_empty() {
                    continue;
                }
                if !raw_path.exists() || raw_path.is_dir() {
                    return self.scan_all();
                }
                if is_ignored_file(raw_path) || !raw_path.is_file() {
                    continue;
                }
                scene_targets.insert(label, scenes_root.join(&rel));
            }
        }

        if asset_targets.is_empty() && scene_targets.is_empty() {
            let total_assets = self
                .shared
                .inner
                .read()
                .map_or(0, |guard| guard.by_uuid.len());
            return Ok(ScanReport {
                total_assets,
                modified_paths: Vec::new(),
                changed: false,
                cache_hits: total_assets,
                hashed_files: 0,
            });
        }

        let mut dirty_assets: Vec<(String, PathBuf)> = asset_targets.into_iter().collect();
        dirty_assets.sort_by(|a, b| a.0.cmp(&b.0));
        let hashed_files = dirty_assets.len();
        let inspected_assets = inspect_dirty_assets_parallel(dirty_assets)?;

        let mut dirty_scenes: Vec<(String, PathBuf)> = scene_targets.into_iter().collect();
        dirty_scenes.sort_by(|a, b| a.0.cmp(&b.0));
        let inspected_scenes = inspect_dirty_scenes_parallel(dirty_scenes);

        let mut modified_paths = Vec::new();
        let mut modified_uuids = Vec::new();
        let mut changed = false;
        let mut needs_full_fallback = false;
        let mut total_assets = 0usize;
        let mut cache_hits = 0usize;
        let mut persist_snapshot: Option<AssetIndexCache> = None;

        {
            let mut guard = self
                .shared
                .inner
                .write()
                .map_err(|_| AssetError::InvalidData("AssetRegistry lock poisoned".to_owned()))?;

            // Detect UUID collision across paths (e.g. external move/copy) and fall back cleanly.
            for (rel_norm, entry) in &inspected_assets {
                if let Some(existing) = guard.by_uuid.get(&entry.meta.uuid)
                    && &existing.relative_path != rel_norm
                {
                    needs_full_fallback = true;
                    break;
                }
            }

            if !needs_full_fallback {
                let mut cache = guard.index_cache.take().unwrap_or_default();
                let (saved_secs, saved_ns) = now_unix_ns();
                cache.schema_version = ASSET_INDEX_CACHE_VERSION;
                cache.saved_at_unix_secs = saved_secs;
                cache.saved_at_unix_ns = saved_ns;

                for (rel_norm, entry) in inspected_assets {
                    // Ensure parent directories of newly added files appear in `folders`.
                    let mut parent = Path::new(&rel_norm).parent();
                    while let Some(dir) = parent {
                        let norm = normalize_rel_path(dir);
                        if norm.is_empty() {
                            break;
                        }
                        guard.folders.insert(norm);
                        parent = dir.parent();
                    }

                    // If this path previously held a different UUID, retire the old UUID entry.
                    if let Some(&old_uuid) = guard.by_path.get(&rel_norm)
                        && old_uuid != entry.meta.uuid
                    {
                        guard.by_uuid.remove(&old_uuid);
                        guard.cached_thumbnails.remove(&old_uuid);
                        changed = true;
                    }

                    let prev_hash = guard
                        .by_uuid
                        .get(&entry.meta.uuid)
                        .map(|r| r.source_hash.clone());
                    let is_new = prev_hash.is_none();
                    let hash_changed = prev_hash
                        .as_deref()
                        .is_some_and(|prev| prev != entry.meta.source_hash);

                    if hash_changed {
                        modified_paths.push(rel_norm.clone());
                        modified_uuids.push(entry.meta.uuid);
                        guard.cached_thumbnails.remove(&entry.meta.uuid);
                        changed = true;
                    } else if is_new {
                        changed = true;
                    }

                    let has_thumbnail =
                        guard.cached_thumbnails.contains(&entry.meta.uuid) && !hash_changed;
                    let name = Path::new(&rel_norm)
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| rel_norm.clone());
                    let modified_ms = entry.modified_ns / 1_000_000;

                    let record = AssetRecord {
                        uuid: entry.meta.uuid,
                        relative_path: rel_norm.clone(),
                        name,
                        kind: entry.meta.kind,
                        file_size: entry.file_size,
                        modified_ms,
                        source_hash: entry.meta.source_hash.clone(),
                        tags: entry.meta.tags.clone(),
                        dependencies: entry.meta.dependencies.clone(),
                        dependents: Vec::new(),
                        sub_assets: entry.sub_assets.clone(),
                        import_settings: entry.meta.import_settings.clone(),
                        has_thumbnail,
                    };

                    if !changed
                        && let Some(prev_rec) = guard.by_uuid.get(&entry.meta.uuid)
                        && (prev_rec.tags != record.tags
                            || prev_rec.import_settings != record.import_settings)
                    {
                        changed = true;
                    }

                    guard.by_path.insert(rel_norm.clone(), entry.meta.uuid);
                    guard.by_uuid.insert(entry.meta.uuid, record);
                    cache.assets.insert(rel_norm, entry);
                }

                for (label, refs) in inspected_scenes {
                    cache.scenes.insert(label, refs);
                }

                let (dependents_by_uuid, external_dependents_by_uuid) =
                    rebuild_dependency_graphs(&mut guard.by_uuid, &cache.assets, &cache.scenes);
                guard.dependents_by_uuid = dependents_by_uuid;
                guard.external_dependents_by_uuid = external_dependents_by_uuid;
                total_assets = guard.by_uuid.len();
                cache_hits = total_assets.saturating_sub(hashed_files);
                persist_snapshot = Some(cache.clone());
                guard.index_cache = Some(cache);
            }
        }

        if needs_full_fallback {
            return self.scan_all();
        }

        if let (Some(path), Some(cache)) = (cache_path.as_deref(), persist_snapshot.as_ref()) {
            save_index_cache(path, cache);
        }

        for uuid in modified_uuids {
            if !self.reimport_uuids.contains(&uuid) {
                self.reimport_uuids.push(uuid);
            }
        }
        if changed {
            self.bump_dirty();
        }

        Ok(ScanReport {
            total_assets,
            modified_paths,
            changed,
            cache_hits,
            hashed_files,
        })
    }

    /// Returns a filtered directory & asset snapshot for the editor Content Browser.
    #[must_use]
    pub fn snapshot(&self, params: &AssetListParams) -> AssetRegistrySnapshot {
        let Ok(guard) = self.shared.inner.read() else {
            return AssetRegistrySnapshot {
                root_dir: "assets".to_owned(),
                folders: Vec::new(),
                assets: Vec::new(),
            };
        };

        let folder_filter = params
            .folder
            .as_deref()
            .map(trim_rel_slashes)
            .filter(|s| !s.is_empty());
        let search_needle = params
            .search
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);
        let tag_filter = params
            .tag
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let folders: Vec<AssetFolderEntry> = guard
            .folders
            .iter()
            .map(|rel| {
                let name = rel.rsplit('/').next().unwrap_or(rel).to_owned();
                AssetFolderEntry {
                    relative_path: rel.clone(),
                    name,
                }
            })
            .collect();

        let mut assets: Vec<AssetRecord> = guard
            .by_uuid
            .values()
            .filter(|rec| {
                if let Some(kind) = params.kind
                    && rec.kind != kind
                {
                    return false;
                }
                if let Some(prefix) = folder_filter.as_deref() {
                    let prefix_slash = format!("{prefix}/");
                    if !rec.relative_path.starts_with(&prefix_slash) {
                        return false;
                    }
                }
                if let Some(tag) = tag_filter
                    && !rec.tags.iter().any(|t| t == tag)
                {
                    return false;
                }
                if let Some(needle) = search_needle.as_deref() {
                    let matched_name = rec.name.to_ascii_lowercase().contains(needle);
                    let matched_path = rec.relative_path.to_ascii_lowercase().contains(needle);
                    let matched_tag = rec
                        .tags
                        .iter()
                        .any(|t| t.to_ascii_lowercase().contains(needle));
                    if !matched_name && !matched_path && !matched_tag {
                        return false;
                    }
                }
                true
            })
            .cloned()
            .collect();

        assets.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));

        AssetRegistrySnapshot {
            root_dir: guard.assets_dir.display().to_string(),
            folders,
            assets,
        }
    }

    /// Creates a directory inside `assets/` at `relative_path`.
    pub fn create_folder(&mut self, relative_path: &str) -> Result<AssetFolderEntry, AssetError> {
        let rel = sanitize_relative_path(relative_path)?;
        let assets_dir = self.assets_dir();
        let abs = assets_dir.join(Path::new(&rel));
        fs::create_dir_all(&abs).map_err(|source| AssetError::Io {
            path: abs,
            source,
        })?;
        self.scan_all()?;
        let name = rel.rsplit('/').next().unwrap_or(&rel).to_owned();
        Ok(AssetFolderEntry {
            relative_path: rel,
            name,
        })
    }

    /// Copies external source files into `assets/<target_folder>`, generates `.b9meta` sidecars, and indexes them.
    pub fn import_external_files(
        &mut self,
        sources: &[PathBuf],
        target_folder: &str,
    ) -> Result<Vec<AssetRecord>, AssetError> {
        let assets_dir = self.assets_dir();
        let clean_folder = trim_rel_slashes(target_folder);
        let dest_dir = if clean_folder.is_empty() {
            assets_dir.clone()
        } else {
            let safe_rel = sanitize_relative_path(&clean_folder)?;
            assets_dir.join(Path::new(&safe_rel))
        };
        fs::create_dir_all(&dest_dir).map_err(|source| AssetError::Io {
            path: dest_dir.clone(),
            source,
        })?;

        let mut imported_rels = Vec::new();
        for src in sources {
            if !src.is_file() {
                return Err(AssetError::InvalidData(format!(
                    "Import source '{}' does not exist or is not a file",
                    src.display()
                )));
            }
            let file_name = src
                .file_name()
                .ok_or_else(|| AssetError::InvalidData("Import source has no filename".to_owned()))?;
            let dest_abs = unique_destination_path(&dest_dir, &file_name.to_string_lossy());
            fs::copy(src, &dest_abs).map_err(|source| AssetError::Io {
                path: dest_abs.clone(),
                source,
            })?;
            load_or_create_meta(&dest_abs)?;
            let rel = normalize_rel_path(
                dest_abs
                    .strip_prefix(&assets_dir)
                    .unwrap_or(dest_abs.as_path()),
            );
            imported_rels.push(rel);
        }

        self.scan_all()?;
        let mut records = Vec::with_capacity(imported_rels.len());
        for rel in imported_rels {
            if let Some(rec) = self.get_by_path(&rel) {
                records.push(rec);
            }
        }
        Ok(records)
    }

    /// Moves or renames an asset and its `*.b9meta` sidecar while preserving its [`AssetUuid`].
    pub fn move_or_rename(
        &mut self,
        uuid: AssetUuid,
        new_relative_path: &str,
    ) -> Result<AssetRecord, AssetError> {
        let clean_new_rel = sanitize_relative_path(new_relative_path)?;
        let assets_dir = self.assets_dir();
        let existing = self.get(uuid).ok_or(AssetError::NotFound(uuid))?;

        if existing.relative_path == clean_new_rel {
            return Ok(existing);
        }
        if self.get_by_path(&clean_new_rel).is_some() {
            return Err(AssetError::DestinationExists(clean_new_rel));
        }

        let old_abs = assets_dir.join(Path::new(&existing.relative_path));
        let new_abs = assets_dir.join(Path::new(&clean_new_rel));
        if new_abs.exists() {
            return Err(AssetError::DestinationExists(clean_new_rel));
        }

        if let Some(parent) = new_abs.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|source| AssetError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }

        move_file_with_fallback(&old_abs, &new_abs)?;

        let old_b9meta = meta_path_for(&old_abs);
        let new_b9meta = meta_path_for(&new_abs);
        if old_b9meta.exists() {
            move_file_with_fallback(&old_b9meta, &new_b9meta)?;
        }

        if let (Some(old_vscript), Some(new_vscript)) = (
            vscript_graph_path_for(&old_abs),
            vscript_graph_path_for(&new_abs),
        ) && old_vscript.exists()
        {
            move_file_with_fallback(&old_vscript, &new_vscript)?;
        }

        // Remove stale Bevy processor `.meta` at the old location so AssetProcessor re-emits cleanly.
        let mut old_bevy_meta_os = old_abs.as_os_str().to_os_string();
        old_bevy_meta_os.push(".meta");
        let old_bevy_meta = PathBuf::from(old_bevy_meta_os);
        if old_bevy_meta.exists() {
            let _ = fs::remove_file(old_bevy_meta);
        }

        self.scan_all()?;
        if !self.relocated_uuids.contains(&uuid) {
            self.relocated_uuids.push(uuid);
        }
        self.bump_dirty();

        self.get(uuid).ok_or(AssetError::NotFound(uuid))
    }

    /// Updates importer settings and optional tags stored inside the `*.b9meta` sidecar of `uuid`.
    pub fn update_import_settings(
        &mut self,
        uuid: AssetUuid,
        import_settings: AssetImportSettings,
        tags: Option<Vec<String>>,
    ) -> Result<AssetRecord, AssetError> {
        let existing = self.get(uuid).ok_or(AssetError::NotFound(uuid))?;
        let abs_path = self.assets_dir().join(Path::new(&existing.relative_path));
        let meta = AssetMetaFile {
            schema_version: CURRENT_META_VERSION,
            uuid,
            kind: existing.kind,
            source_hash: existing.source_hash.clone(),
            tags: tags.unwrap_or(existing.tags),
            dependencies: existing.dependencies,
            import_settings,
        };
        save_meta_file(&abs_path, &meta)?;
        self.rescan_paths(&[abs_path])?;
        if !self.reimport_uuids.contains(&uuid) {
            self.reimport_uuids.push(uuid);
        }
        self.bump_dirty();
        self.get(uuid).ok_or(AssetError::NotFound(uuid))
    }

    /// Deletes an indexed asset and its `*.b9meta` sidecar, checking reverse dependents unless `force` is `true`.
    pub fn delete_asset(
        &mut self,
        uuid: AssetUuid,
        force: bool,
    ) -> Result<Vec<AssetUuid>, AssetError> {
        let existing = self.get(uuid).ok_or(AssetError::NotFound(uuid))?;
        let desc_dependents = self.shared.describe_dependents(uuid);
        let asset_dependents = existing.dependents.clone();

        if !force && !desc_dependents.is_empty() {
            return Err(AssetError::HasDependents {
                uuid,
                dependents: desc_dependents,
            });
        }

        let abs_path = self.assets_dir().join(Path::new(&existing.relative_path));
        if abs_path.exists() {
            fs::remove_file(&abs_path).map_err(|source| AssetError::Io {
                path: abs_path.clone(),
                source,
            })?;
        }
        let b9meta = meta_path_for(&abs_path);
        if b9meta.exists() {
            let _ = fs::remove_file(&b9meta);
        }
        if let Some(vscript) = vscript_graph_path_for(&abs_path)
            && vscript.exists()
        {
            let _ = fs::remove_file(&vscript);
        }

        self.shared.set_has_thumbnail(uuid, false);
        self.scan_all()?;
        self.bump_dirty();
        Ok(asset_dependents)
    }

    fn bump_dirty(&mut self) {
        self.revision = self.revision.saturating_add(1);
        self.dirty = true;
    }
}

fn trim_rel_slashes(raw: &str) -> String {
    raw.replace('\\', "/").trim_matches('/').to_owned()
}

fn normalize_rel_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/").trim_matches('/').to_owned()
}

fn sanitize_relative_path(raw: &str) -> Result<String, AssetError> {
    let replaced = raw.replace('\\', "/");
    let trimmed = replaced.trim().trim_start_matches('/');
    if trimmed.is_empty() {
        return Err(AssetError::InvalidRelativePath(raw.to_owned()));
    }
    let path = Path::new(trimmed);
    let mut parts = Vec::new();
    for comp in path.components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy();
                if s.is_empty() {
                    continue;
                }
                parts.push(s.into_owned());
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(AssetError::InvalidRelativePath(raw.to_owned()));
            }
        }
    }
    if parts.is_empty() {
        return Err(AssetError::InvalidRelativePath(raw.to_owned()));
    }
    Ok(parts.join("/"))
}

fn should_skip_walk_entry(path: &Path, root: &Path) -> bool {
    if path == root {
        return false;
    }
    path.file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|name| name == ".cache" || name == "imported_assets" || name == "target" || name.starts_with('.'))
}

fn unique_destination_path(dest_dir: &Path, filename: &str) -> PathBuf {
    let candidate = dest_dir.join(filename);
    if !candidate.exists() {
        return candidate;
    }
    let path = Path::new(filename);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("asset");
    let ext = path.extension().and_then(|s| s.to_str());

    let mut counter = 1u32;
    loop {
        let next_name = match ext {
            Some(e) => format!("{stem}_{counter}.{e}"),
            None => format!("{stem}_{counter}"),
        };
        let next = dest_dir.join(next_name);
        if !next.exists() {
            return next;
        }
        counter += 1;
    }
}

fn move_file_with_fallback(from: &Path, to: &Path) -> Result<(), AssetError> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    fs::copy(from, to).map_err(|source| AssetError::Io {
        path: to.to_path_buf(),
        source,
    })?;
    fs::remove_file(from).map_err(|source| AssetError::Io {
        path: from.to_path_buf(),
        source,
    })
}

fn derive_default_index_cache_path(assets_dir: &Path) -> Option<PathBuf> {
    let is_named_assets = assets_dir
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|name| name == "assets");
    let root = if is_named_assets {
        let parent = assets_dir.parent()?;
        if parent.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            parent.to_path_buf()
        }
    } else {
        assets_dir.to_path_buf()
    };
    Some(root.join(DEFAULT_DDC_SUBDIR).join(ASSET_INDEX_CACHE_FILENAME))
}

fn now_unix_ns() -> (u64, u64) {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or((0, 0), |d| {
        let nanos = u64::try_from(d.as_nanos()).unwrap_or(u64::MAX);
        (d.as_secs(), nanos)
    })
}

fn file_mtime_ns(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
}

const fn is_mtime_racy_clean_safe(mtime_ns: u64, saved_at_ns: u64, now_ns: u64) -> bool {
    mtime_ns > 0
        && mtime_ns.saturating_add(RACY_CLEAN_WINDOW_NS) <= saved_at_ns
        && mtime_ns.saturating_add(RACY_CLEAN_WINDOW_NS) <= now_ns
}

fn load_index_cache(path: &Path) -> Option<AssetIndexCache> {
    let raw = fs::read_to_string(path).ok()?;
    let cache: AssetIndexCache = ron::de::from_str(&raw).ok()?;
    (cache.schema_version == ASSET_INDEX_CACHE_VERSION).then_some(cache)
}

fn save_index_cache(path: &Path, cache: &AssetIndexCache) {
    let Some(parent) = path.parent() else {
        return;
    };
    if let Err(err) = fs::create_dir_all(parent) {
        tracing::debug!(
            path = %parent.display(),
            error = %err,
            "skipping asset index cache persistence (cache directory not writable)"
        );
        return;
    }
    let encoded = match ron::ser::to_string(cache) {
        Ok(encoded) => encoded,
        Err(err) => {
            tracing::warn!(
                path = %path.display(),
                error = %err,
                "failed to serialize asset index cache"
            );
            return;
        }
    };
    let tmp_name = format!(
        "{}.{}.tmp",
        ASSET_INDEX_CACHE_FILENAME,
        std::process::id()
    );
    let tmp_path = parent.join(tmp_name);
    if fs::write(&tmp_path, &encoded).is_ok() {
        if fs::rename(&tmp_path, path).is_err() {
            let _ = fs::remove_file(&tmp_path);
            let _ = fs::write(path, &encoded);
        }
    } else {
        let _ = fs::write(path, &encoded);
    }
}

fn inspect_single_asset(abs_path: &Path) -> Result<CachedAssetEntry, AssetError> {
    let (meta, _meta_written) = load_or_create_meta(abs_path)?;
    let fs_meta = fs::metadata(abs_path).map_err(|source| AssetError::Io {
        path: abs_path.to_path_buf(),
        source,
    })?;
    let meta_fs = fs::metadata(meta_path_for(abs_path)).ok();
    let sub_assets = if meta.kind == AssetKind::GltfModel {
        inspect_gltf_sub_assets(abs_path)
    } else {
        Vec::new()
    };
    let scanned_text_deps = extract_all_uuid_references_from_text_asset(abs_path);

    Ok(CachedAssetEntry {
        file_size: fs_meta.len(),
        modified_ns: file_mtime_ns(&fs_meta),
        meta_file_size: meta_fs.as_ref().map_or(0, fs::Metadata::len),
        meta_modified_ns: meta_fs.as_ref().map_or(0, file_mtime_ns),
        meta,
        sub_assets,
        scanned_text_deps,
    })
}

fn inspect_dirty_assets_parallel(
    items: Vec<(String, PathBuf)>,
) -> Result<Vec<(String, CachedAssetEntry)>, AssetError> {
    if items.is_empty() {
        return Ok(Vec::new());
    }
    if items.len() == 1 {
        let (rel, abs) = items.into_iter().next().unwrap();
        let entry = inspect_single_asset(&abs)?;
        return Ok(vec![(rel, entry)]);
    }

    let worker_count = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(8)
        .min(items.len());
    if worker_count <= 1 {
        let mut out = Vec::with_capacity(items.len());
        for (rel, abs) in items {
            out.push((rel, inspect_single_asset(&abs)?));
        }
        return Ok(out);
    }

    let chunk_size = items.len().div_ceil(worker_count);
    let mut results = Vec::with_capacity(items.len());
    std::thread::scope(|scope| -> Result<(), AssetError> {
        let mut handles = Vec::with_capacity(worker_count);
        for chunk in items.chunks(chunk_size) {
            handles.push(scope.spawn(move || {
                let mut local = Vec::with_capacity(chunk.len());
                for (rel, abs) in chunk {
                    local.push((rel.clone(), inspect_single_asset(abs)?));
                }
                Ok::<Vec<(String, CachedAssetEntry)>, AssetError>(local)
            }));
        }
        for handle in handles {
            let local = handle
                .join()
                .map_err(|_| AssetError::InvalidData("asset scan worker panicked".to_owned()))??;
            results.extend(local);
        }
        Ok(())
    })?;
    Ok(results)
}

fn inspect_single_scene(abs_path: &Path) -> Option<CachedSceneRefs> {
    let fs_meta = fs::metadata(abs_path).ok()?;
    let referenced_uuids = extract_all_uuid_references_from_text_asset(abs_path);
    Some(CachedSceneRefs {
        file_size: fs_meta.len(),
        modified_ns: file_mtime_ns(&fs_meta),
        referenced_uuids,
    })
}

fn inspect_dirty_scenes_parallel(items: Vec<(String, PathBuf)>) -> Vec<(String, CachedSceneRefs)> {
    if items.is_empty() {
        return Vec::new();
    }
    if items.len() == 1 {
        let (label, abs) = items.into_iter().next().unwrap();
        return inspect_single_scene(&abs)
            .map(|refs| vec![(label, refs)])
            .unwrap_or_default();
    }

    let worker_count = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(8)
        .min(items.len());
    if worker_count <= 1 {
        return items
            .into_iter()
            .filter_map(|(label, abs)| inspect_single_scene(&abs).map(|r| (label, r)))
            .collect();
    }

    let chunk_size = items.len().div_ceil(worker_count);
    let mut results = Vec::with_capacity(items.len());
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(worker_count);
        for chunk in items.chunks(chunk_size) {
            handles.push(scope.spawn(move || {
                let mut local = Vec::with_capacity(chunk.len());
                for (label, abs) in chunk {
                    if let Some(refs) = inspect_single_scene(abs) {
                        local.push((label.clone(), refs));
                    }
                }
                local
            }));
        }
        for handle in handles {
            if let Ok(local) = handle.join() {
                results.extend(local);
            }
        }
    });
    results
}

fn rebuild_dependency_graphs(
    by_uuid: &mut HashMap<AssetUuid, AssetRecord>,
    assets_cache: &HashMap<String, CachedAssetEntry>,
    scenes_cache: &HashMap<String, CachedSceneRefs>,
) -> (
    HashMap<AssetUuid, BTreeSet<AssetUuid>>,
    HashMap<AssetUuid, Vec<String>>,
) {
    let known_uuids: HashSet<AssetUuid> = by_uuid.keys().copied().collect();
    let mut dependents_by_uuid: HashMap<AssetUuid, BTreeSet<AssetUuid>> = HashMap::new();

    for rec in by_uuid.values_mut() {
        rec.dependents.clear();
    }

    let asset_uuids: Vec<AssetUuid> = by_uuid.keys().copied().collect();
    for asset_uuid in asset_uuids {
        let rel_path = by_uuid[&asset_uuid].relative_path.clone();
        let mut deps: BTreeSet<AssetUuid> = assets_cache
            .get(&rel_path)
            .map(|cached| cached.meta.dependencies.as_slice())
            .unwrap_or(&[])
            .iter()
            .copied()
            .filter(|d| *d != asset_uuid && known_uuids.contains(d))
            .collect();
        if let Some(cached) = assets_cache.get(&rel_path) {
            for &scanned_dep in &cached.scanned_text_deps {
                if scanned_dep != asset_uuid && known_uuids.contains(&scanned_dep) {
                    deps.insert(scanned_dep);
                }
            }
        }
        let dep_vec: Vec<AssetUuid> = deps.iter().copied().collect();
        for dep in &dep_vec {
            dependents_by_uuid
                .entry(*dep)
                .or_default()
                .insert(asset_uuid);
        }
        if let Some(rec) = by_uuid.get_mut(&asset_uuid) {
            rec.dependencies = dep_vec;
        }
    }

    let mut external_dependents_by_uuid: HashMap<AssetUuid, Vec<String>> = HashMap::new();
    let mut scene_labels: Vec<&String> = scenes_cache.keys().collect();
    scene_labels.sort();
    for label in scene_labels {
        let Some(scene_refs) = scenes_cache.get(label) else {
            continue;
        };
        if scene_refs.referenced_uuids.is_empty() {
            continue;
        }
        let scene_label = format!("scene:{label}");
        for &ref_uuid in &scene_refs.referenced_uuids {
            if known_uuids.contains(&ref_uuid) {
                external_dependents_by_uuid
                    .entry(ref_uuid)
                    .or_default()
                    .push(scene_label.clone());
            }
        }
    }

    for (&uuid, deps) in &dependents_by_uuid {
        if let Some(rec) = by_uuid.get_mut(&uuid) {
            rec.dependents = deps.iter().copied().collect();
        }
    }

    (dependents_by_uuid, external_dependents_by_uuid)
}

fn strip_under_root(path: &Path, root: &Path, canonical_root: Option<&Path>) -> Option<PathBuf> {
    if let Ok(rel) = path.strip_prefix(root) {
        return Some(rel.to_path_buf());
    }
    if let Some(canon_root) = canonical_root {
        if let Ok(rel) = path.strip_prefix(canon_root) {
            return Some(rel.to_path_buf());
        }
        if let Ok(canon_path) = fs::canonicalize(path)
            && let Ok(rel) = canon_path.strip_prefix(canon_root)
        {
            return Some(rel.to_path_buf());
        }
    }
    None
}
