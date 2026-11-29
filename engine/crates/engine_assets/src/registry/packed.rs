//! Mount immutable UUID sidecars without walking the filesystem or generating metadata.

use std::{
    collections::HashMap,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
};

use super::{AssetRegistryInner, SharedAssetRegistry};
use crate::{pak::PakArchive, AssetMetaFile, CURRENT_META_VERSION};
use engine_protocol::AssetRecord;

#[derive(Debug)]
pub(super) struct PackedStore {
    archive: Arc<PakArchive>,
    prefix: String,
    scratch: tempfile::TempDir,
    files: Mutex<HashMap<String, tempfile::TempPath>>,
}

impl PackedStore {
    pub(super) fn asset_key(&self, relative: &str) -> String {
        format!("{}{relative}", self.prefix)
    }

    // Path-only consumers (Kira streams, Rhai, synchronous tilemap/prefab readers).
    // Never use a member name as a host path. Keep the handle alive until the game exits.
    pub(super) fn materialize(&self, key: &str) -> io::Result<PathBuf> {
        let mut files = self
            .files
            .lock()
            .map_err(|_| io::Error::other("pak cache lock poisoned"))?;
        if let Some(file) = files.get(key) {
            return Ok(file.to_path_buf());
        }
        let bytes = self.archive.read(key)?;
        let ext = Path::new(key)
            .extension()
            .and_then(|s| s.to_str())
            .filter(|s| s.len() <= 16 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
            .unwrap_or("bin");
        let mut file = tempfile::Builder::new()
            .suffix(&format!(".{ext}"))
            .tempfile_in(self.scratch.path())?;
        file.write_all(&bytes)?;
        let path = file.into_temp_path();
        let result = path.to_path_buf();
        files.insert(key.to_owned(), path);
        Ok(result)
    }
}

impl SharedAssetRegistry {
    /// Reads the shipped `.b9meta` records under the mounted asset directory. Source payloads
    /// are not read until first use; unindexed dependencies can still be loaded by path.
    pub fn from_pak(archive: Arc<PakArchive>, assets_dir: &str) -> io::Result<Self> {
        let prefix = if assets_dir.is_empty() {
            String::new()
        } else {
            format!("{assets_dir}/")
        };
        let scratch = tempfile::Builder::new().prefix("bevy9-game-").tempdir()?;
        let mut index = AssetRegistryInner {
            assets_dir: scratch.path().to_path_buf(),
            ..Default::default()
        };
        for key in archive.paths() {
            let Some(rel) = key
                .strip_prefix(&prefix)
                .and_then(|p| p.strip_suffix(".b9meta"))
            else {
                continue;
            };
            let err = |reason: &str| {
                io::Error::new(io::ErrorKind::InvalidData, format!("{key}: {reason}"))
            };
            let meta: AssetMetaFile =
                ron::de::from_bytes(&archive.read(key)?).map_err(|e| err(&e.to_string()))?;
            if meta.schema_version != CURRENT_META_VERSION || index.by_uuid.contains_key(&meta.uuid)
            {
                return Err(err("unsupported metadata or duplicate asset UUID"));
            }
            let size = archive
                .size(&format!("{prefix}{rel}"))
                .ok_or_else(|| err("missing asset"))?;
            let record = AssetRecord {
                uuid: meta.uuid,
                relative_path: rel.into(),
                name: rel.rsplit('/').next().unwrap_or(rel).into(),
                kind: meta.kind,
                file_size: size,
                modified_ms: 0,
                source_hash: meta.source_hash,
                tags: meta.tags,
                dependencies: meta.dependencies,
                import_settings: meta.import_settings,
                dependents: Vec::new(),
                sub_assets: Vec::new(),
                has_thumbnail: false,
            };
            index.by_path.insert(rel.into(), meta.uuid);
            index.by_uuid.insert(meta.uuid, record);
        }
        Ok(Self {
            inner: Arc::new(RwLock::new(index)),
            packed: Some(Arc::new(PackedStore {
                archive,
                prefix,
                scratch,
                files: Mutex::default(),
            })),
        })
    }

    /// Whether the registry is backed by a read-only game package.
    pub fn is_packed(&self) -> bool {
        self.packed.is_some()
    }

    /// Resolve an asset-relative (or project-relative) script API argument in a mounted package.
    /// `None` means no package is mounted; a missing package entry must not fall back to disk.
    pub fn packaged_file(&self, path: &str) -> Option<io::Result<PathBuf>> {
        let store = self.packed.as_ref()?;
        let asset = store.asset_key(path);
        Some(store.materialize(if store.archive.size(&asset).is_some() {
            &asset
        } else {
            path
        }))
    }

    pub(crate) fn read_asset_file(&self, rel: &str) -> io::Result<Vec<u8>> {
        match &self.packed {
            Some(p) => p.archive.read(&p.asset_key(rel)),
            None => std::fs::read(self.assets_dir().join(rel)),
        }
    }
}
