use std::{fs, io::Write, path::Path};

use anyhow::{ensure, Context, Result};
use engine_project_settings::RuntimeDefaults;
use serde::{Deserialize, Serialize};
use toml_edit::{DocumentMut, Item, TableLike};

use super::{default_mode, default_startup_scene, parse_manifest, RawManifest};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StartupSettings {
    #[serde(default = "default_mode")]
    pub(super) default_mode: String,
    #[serde(default = "default_startup_scene")]
    pub(super) startup_scene: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    input_mapping: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct ProjectSettings {
    project: StartupSettings,
    #[serde(flatten)]
    defaults: RuntimeDefaults,
}

impl From<RawManifest> for ProjectSettings {
    fn from(manifest: RawManifest) -> Self {
        Self {
            project: manifest.project.startup,
            defaults: manifest.defaults,
        }
    }
}

pub(crate) fn load(root: &Path) -> Result<ProjectSettings> {
    let content =
        fs::read_to_string(root.join("project.toml")).context("Cannot read project.toml")?;
    Ok(parse_manifest(&content)?.into())
}

fn check_relative_file(base: &Path, path: &str, extension: &str) -> Result<()> {
    ensure!(
        path.ends_with(extension)
            && !path.contains(['\\', ':', '#'])
            && !Path::new(path).is_absolute()
            && !path.split('/').any(|s| s == ".." || s.is_empty()),
        "Expected a relative {extension} path inside '{}': {path}",
        base.display()
    );
    let file = base
        .join(path)
        .canonicalize()
        .with_context(|| format!("File not found: {path}"))?;
    ensure!(
        file.starts_with(base) && file.is_file(),
        "Not a project file: {path}"
    );
    Ok(())
}

pub(crate) fn save(root: &Path, expected: ProjectSettings, next: ProjectSettings) -> Result<()> {
    let root = root.canonicalize()?;
    let path = root.join("project.toml");
    ensure!(
        path.symlink_metadata()?.is_file(),
        "Expected a regular project.toml file"
    );
    let content = fs::read_to_string(&path)?;
    let manifest = parse_manifest(&content)?;
    let assets = root.join(&manifest.project.assets_dir);
    ensure!(
        ProjectSettings::from(manifest) == expected,
        "Project settings changed on disk. Reopen Project Settings before saving."
    );
    ensure!(
        matches!(next.project.default_mode.as_str(), "2d" | "3d" | "hybrid"),
        "Invalid project mode"
    );
    check_relative_file(&root, &next.project.startup_scene, ".level.ron")?;
    if let Some(mapping) = &next.project.input_mapping {
        let assets = assets
            .canonicalize()
            .context("Cannot resolve the project's assets directory")?;
        ensure!(
            assets.starts_with(&root),
            "Assets directory is outside the project"
        );
        check_relative_file(&assets, mapping, ".input.ron")?;
    }
    next.defaults.audio.validate().map_err(anyhow::Error::msg)?;
    next.defaults.vfx.validate().map_err(anyhow::Error::msg)?;
    next.defaults.terrain.validate().map_err(anyhow::Error::msg)?;
    next.defaults
        .networking
        .validate()
        .map_err(anyhow::Error::msg)?;
    if expected == next {
        return Ok(());
    }

    // Patch just the changed leaves. Keep unrelated/unknown keys, comments,
    // and implicit defaults in hand-authored manifests (including inline tables).
    let mut doc: DocumentMut = content.parse()?;
    apply_changes(
        doc.as_table_mut(),
        &toml::Table::try_from(&expected)?,
        &toml::Table::try_from(&next)?,
    )?;
    let mut temp = tempfile::NamedTempFile::new_in(&root)?;
    temp.as_file()
        .set_permissions(fs::metadata(&path)?.permissions())?;
    temp.write_all(doc.to_string().as_bytes())?;
    temp.as_file().sync_all()?;
    temp.persist(&path).context("Cannot replace project.toml")?;
    Ok(())
}

fn apply_changes(
    dest: &mut dyn TableLike,
    before: &toml::Table,
    after: &toml::Table,
) -> Result<()> {
    for key in before.keys() {
        if !after.contains_key(key) {
            dest.remove(key);
        }
    }
    for (key, new) in after.iter() {
        let old = before.get(key);
        if old == Some(new) {
            continue;
        }
        if let (Some(prev), Some(next)) = (old.and_then(toml::Value::as_table), new.as_table()) {
            if !dest.contains_key(key) {
                dest.insert(key, Item::Table(Default::default()));
            }
            let target = dest
                .get_mut(key)
                .and_then(Item::as_table_like_mut)
                .context("Expected a settings table")?;
            apply_changes(target, prev, next)?;
        } else {
            let mut value: toml_edit::Value = new.to_string().parse()?;
            if let Some(previous) = dest.get_mut(key).and_then(Item::as_value_mut) {
                *value.decor_mut() = previous.decor().clone();
                *previous = value;
            } else {
                dest.insert(key, Item::Value(value));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("levels")).unwrap();
        fs::create_dir(root.join("content")).unwrap();
        fs::write(root.join("levels/main.level.ron"), "()").unwrap();
        fs::write(root.join("content/play.input.ron"), "()").unwrap();
        fs::write(root.join("project.toml"), "schema_version = 1\n[project]\nname = 'Game'\nassets_dir = 'content'\nstartup_scene = 'levels/main.level.ron'\n# custom metadata\n[extension]\ntoken = 99\n").unwrap();
        dir
    }

    #[test]
    fn edits_and_clears_settings_without_replacing_unrelated_metadata() {
        let dir = project();
        let root = dir.path();
        let original = load(root).unwrap();
        let mut edited = original.clone();
        edited.project.default_mode = "hybrid".into();
        edited.project.input_mapping = Some("play.input.ron".into());
        edited.defaults.render.profile = engine_project_settings::RenderProfile::High;
        edited.defaults.physics.memberships = 8;
        edited.defaults.audio.music.gain = 0.25;
        edited.defaults.vfx.enabled = true;
        edited.defaults.vfx.lighting_2d = true;
        edited.defaults.vfx.max_particles_per_emitter = 16_384;
        edited.defaults.vfx.shadow_ray_steps = 64;
        edited.defaults.terrain.enabled = true;
        edited.defaults.terrain.max_foliage_instances = 48_000;
        edited.defaults.networking.enabled = true;
        edited.defaults.networking.tick_rate = 64;
        edited.defaults.networking.snapshot_rate = 32;
        edited.defaults.networking.max_clients = 24;
        edited.defaults.networking.default_port = 8888;
        save(root, original.clone(), edited.clone()).unwrap();
        assert_eq!(load(root).unwrap(), edited);
        assert!(save(root, original.clone(), original.clone()).is_err());
        save(root, edited, original.clone()).unwrap();
        assert_eq!(load(root).unwrap(), original);
        let text = fs::read_to_string(root.join("project.toml")).unwrap();
        assert!(text.contains("# custom metadata\n[extension]\ntoken = 99"));
        assert!(!text.contains("input_mapping"));
    }

    #[test]
    fn invalid_settings_leave_manifest_intact() {
        let dir = project();
        let root = dir.path();
        let bytes = fs::read(root.join("project.toml")).unwrap();
        let original = load(root).unwrap();
        for change in [
            |s: &mut ProjectSettings| s.project.startup_scene = "missing.level.ron".into(),
            |s: &mut ProjectSettings| {
                s.project.input_mapping = Some("../content/play.input.ron".into());
            },
            |s: &mut ProjectSettings| s.defaults.audio.master.low_pass_hz = 0.,
            |s: &mut ProjectSettings| s.defaults.vfx.max_particles_per_emitter = 4,
            |s: &mut ProjectSettings| s.defaults.vfx.shadow_ray_steps = 512,
            |s: &mut ProjectSettings| s.defaults.terrain.max_foliage_instances = 10,
            |s: &mut ProjectSettings| s.defaults.networking.snapshot_rate = 120,
            |s: &mut ProjectSettings| s.defaults.networking.default_port = 80,
            |s: &mut ProjectSettings| s.project.default_mode = "4d".into(),
        ] {
            let mut next = original.clone();
            change(&mut next);
            assert!(save(root, original.clone(), next).is_err());
            assert_eq!(fs::read(root.join("project.toml")).unwrap(), bytes);
        }
    }
}
