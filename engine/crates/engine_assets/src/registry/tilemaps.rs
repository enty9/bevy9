use std::path::{Path, PathBuf};

use engine_core::AssetUuid;
use engine_protocol::{AssetKind, AssetRecord};

use super::AssetRegistry;
use crate::{
    compute_file_blake3,
    pak::package_key,
    tilemap::{parse_tilemap, write_tilemap},
    AssetError, TilemapAsset,
};

impl AssetRegistry {
    fn editable_map_path(&self, relative: &str) -> Result<PathBuf, AssetError> {
        let invalid = || AssetError::InvalidRelativePath(relative.into());
        if self.shared().is_packed()
            || package_key(Path::new(relative)).is_err()
            || !relative.ends_with(".tilemap.ron")
            || relative
                .split('/')
                .any(|s| s.starts_with('.') || s.is_empty())
        {
            return Err(invalid());
        }
        let root = self.assets_dir().canonicalize().map_err(|_| invalid())?;
        let path = root.join(relative);
        if !path
            .parent()
            .ok_or_else(invalid)?
            .canonicalize()
            .is_ok_and(|p| p.starts_with(&root))
            || path.is_symlink()
        {
            return Err(invalid());
        }
        Ok(path)
    }

    /// Opens the indexed source document and its revision for optimistic edits.
    pub fn open_tilemap(&self, uuid: AssetUuid) -> Result<(TilemapAsset, String), AssetError> {
        let record = self
            .get(uuid)
            .filter(|r| r.kind == AssetKind::Tilemap)
            .ok_or(AssetError::NotFound(uuid))?;
        let path = self.editable_map_path(&record.relative_path)?;
        let bytes = std::fs::read(&path).map_err(|source| AssetError::Io {
            path: path.clone(),
            source,
        })?;
        Ok((
            parse_tilemap(&path, &bytes)?,
            blake3::hash(&bytes).to_hex().to_string(),
        ))
    }

    /// Creates a new map in an existing content folder without replacing another asset.
    pub fn create_tilemap(
        &mut self,
        relative: &str,
        map: &TilemapAsset,
    ) -> Result<AssetRecord, AssetError> {
        let path = self.editable_map_path(relative)?;
        write_tilemap(&path, map, false)?;
        self.scan_all()?;
        self.get_by_path(relative)
            .ok_or_else(|| AssetError::InvalidData("new tilemap not indexed".into()))
    }

    /// Saves by UUID (including after a move), preserving the sidecar and rejecting stale drafts.
    pub fn update_tilemap(
        &mut self,
        uuid: AssetUuid,
        hash: &str,
        map: &TilemapAsset,
    ) -> Result<AssetRecord, AssetError> {
        let record = self
            .get(uuid)
            .filter(|r| r.kind == AssetKind::Tilemap)
            .ok_or(AssetError::NotFound(uuid))?;
        let path = self.editable_map_path(&record.relative_path)?;
        if compute_file_blake3(&path)? != hash {
            return Err(AssetError::InvalidData(
                "tilemap changed on disk; reopen before saving".into(),
            ));
        }
        write_tilemap(&path, map, true)?;
        self.scan_all()?;
        self.get(uuid).ok_or(AssetError::NotFound(uuid))
    }
}
