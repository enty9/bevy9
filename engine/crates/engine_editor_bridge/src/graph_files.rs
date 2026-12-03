//! File operations shared by project graph editors.

use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

use bevy_ecs::world::World;
use bevy_remote::{error_codes, BrpError};
use engine_assets::AssetRegistry;
use engine_core::ProjectPaths;

pub(super) fn resolve_assets_dir(world: &World) -> Result<PathBuf, BrpError> {
    world
        .get_resource::<AssetRegistry>()
        .map(AssetRegistry::assets_dir)
        .or_else(|| {
            world
                .get_resource::<ProjectPaths>()
                .map(|p| p.assets_dir.clone())
        })
        .ok_or_else(|| BrpError::resource_not_present("AssetRegistry"))
}

/// Call with a normalized relative key. Check existing ancestors even for new files.
pub(super) fn resolve_inside_assets_dir(root: &Path, key: &str) -> Result<PathBuf, BrpError> {
    let root = root.canonicalize().map_err(BrpError::internal)?;
    let candidate = root.join(key);
    for ancestor in candidate.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(BrpError::internal(e)),
            Ok(_)
                if ancestor
                    .canonicalize()
                    .map_err(BrpError::internal)?
                    .starts_with(&root) =>
            {
                return Ok(candidate)
            }
            Ok(_) => break,
        }
    }
    Err(BrpError {
        code: error_codes::INVALID_PARAMS,
        message: format!("path '{key}' resolves outside project assets directory"),
        data: None,
    })
}

pub(super) fn write_file_atomic(target: &Path, content: &str) -> Result<(), BrpError> {
    let parent = target
        .parent()
        .ok_or_else(|| BrpError::internal("missing parent directory"))?;
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(BrpError::internal)?;
    temp.write_all(content.as_bytes())
        .map_err(BrpError::internal)?;
    temp.persist(target).map_err(BrpError::internal)?;
    Ok(())
}
