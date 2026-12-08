use std::{
    fs,
    path::{Path, PathBuf},
    sync::OnceLock,
};

use anyhow::Context;
use serde::{Deserialize, Serialize};

pub(crate) mod settings;

const SUPPORTED_MANIFEST_VERSION: u32 = 1;

static ENGINE_ROOT_CACHE: OnceLock<Option<PathBuf>> = OnceLock::new();

/// Metadata for a `.level.ron` scene file discovered inside a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneFileEntry {
    /// Display name derived from the scene filename without `.level.ron`.
    pub name: String,
    /// Forward-slash-normalized path relative to the project root.
    pub relative_path: String,
    /// Full filesystem path to the scene file.
    pub absolute_path: String,
}

/// Resolved metadata summary for a Bevy9 project manifest (`project.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSummary {
    /// Human-readable project name.
    pub name: String,
    /// Unique project identifier.
    pub id: String,
    /// Project version string.
    pub version: String,
    /// Default world mode (`"2d"`, `"3d"`, or `"hybrid"`).
    pub default_mode: String,
    /// Relative path to the startup scene file.
    pub startup_scene: String,
    /// Canonical project root directory path.
    pub root_dir: String,
    /// Canonical path to `project.toml`.
    pub manifest_path: String,
    /// Resolved path to the project's assets directory.
    pub assets_dir: String,
    /// Resolved path to the project's scenes directory.
    pub scenes_dir: String,
    /// Resolved path to the project's scripts directory.
    pub scripts_dir: String,
    /// Discovered `.level.ron` scene files (empty when loaded via [`load_project_manifest_only`]).
    pub scenes: Vec<SceneFileEntry>,
}

#[derive(Debug, Deserialize)]
struct RawManifest {
    schema_version: u32,
    project: RawProjectSection,
    #[serde(flatten)]
    defaults: engine_project_settings::RuntimeDefaults,
}

#[derive(Debug, Deserialize)]
struct RawProjectSection {
    name: String,
    #[serde(default)]
    id: String,
    #[serde(default = "default_version")]
    version: String,
    #[serde(flatten)]
    startup: settings::StartupSettings,
    #[serde(default = "default_assets_dir")]
    assets_dir: String,
    #[serde(default = "default_scenes_dir")]
    scenes_dir: String,
    #[serde(default = "default_scripts_dir")]
    scripts_dir: String,
}

fn default_version() -> String {
    "0.1.0".to_owned()
}

fn default_mode() -> String {
    "3d".to_owned()
}

fn default_startup_scene() -> String {
    "scenes/main.level.ron".to_owned()
}

fn default_assets_dir() -> String {
    "assets".to_owned()
}

fn default_scenes_dir() -> String {
    "scenes".to_owned()
}

fn default_scripts_dir() -> String {
    "scripts".to_owned()
}

/// Discovers and caches the Bevy9 engine workspace root directory.
pub fn discover_engine_root() -> Option<PathBuf> {
    ENGINE_ROOT_CACHE
        .get_or_init(discover_engine_root_uncached)
        .clone()
}

/// Discovers the Bevy9 engine workspace root directory without consulting the process cache.
pub fn discover_engine_root_uncached() -> Option<PathBuf> {
    if let Some(raw) = std::env::var_os("BEVY9_ENGINE_DIR") {
        let candidate = PathBuf::from(raw);
        if is_engine_root(&candidate) {
            return Some(fs::canonicalize(&candidate).unwrap_or(candidate));
        }
    }

    if let Some(manifest_dir) = option_env!("CARGO_MANIFEST_DIR")
        && let Some(found) = find_engine_in_ancestors(Path::new(manifest_dir))
    {
        return Some(found);
    }

    if let Ok(cwd) = std::env::current_dir()
        && let Some(found) = find_engine_in_ancestors(&cwd)
    {
        return Some(found);
    }

    if let Ok(exe) = std::env::current_exe()
        && let Some(found) = find_engine_in_ancestors(&exe)
    {
        return Some(found);
    }

    None
}

fn find_engine_in_ancestors(start: &Path) -> Option<PathBuf> {
    for ancestor in start.ancestors() {
        if is_engine_root(ancestor) {
            return Some(fs::canonicalize(ancestor).unwrap_or_else(|_| ancestor.to_path_buf()));
        }
        let nested_engine = ancestor.join("engine");
        if is_engine_root(&nested_engine) {
            return Some(fs::canonicalize(&nested_engine).unwrap_or(nested_engine));
        }
    }
    None
}

fn is_engine_root(dir: &Path) -> bool {
    dir.join("Cargo.toml").is_file() && dir.join("crates/engine_runtime/Cargo.toml").is_file()
}

/// Lists built-in sample projects from `engine/samples` using manifest-only metadata.
pub fn list_sample_projects() -> Vec<ProjectSummary> {
    let Some(engine_root) = discover_engine_root() else {
        return Vec::new();
    };
    let samples_dir = engine_root.join("samples");
    let Ok(entries) = fs::read_dir(&samples_dir) else {
        return Vec::new();
    };

    let mut samples = Vec::new();
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if (file_type.is_dir() || (file_type.is_symlink() && path.is_dir()))
            && path.join("project.toml").is_file()
            && let Ok(summary) = load_project_manifest_only(&path)
        {
            samples.push(summary);
        }
    }

    samples.sort_by_key(|sample| {
        let folder = Path::new(&sample.root_dir)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        let rank = match folder {
            "sandbox_3d" => 0,
            "sandbox_2d" => 1,
            "empty_project" => 2,
            _ => 3,
        };
        (rank, sample.name.to_lowercase())
    });

    samples
}

/// Loads and validates `project.toml` without walking the project's `scenes/` directory.
///
/// The returned [`ProjectSummary`] has an empty `scenes` list.
pub fn load_project_manifest_only(path: &Path) -> anyhow::Result<ProjectSummary> {
    let manifest_path = if path.is_dir() {
        path.join("project.toml")
    } else {
        path.to_path_buf()
    };

    let canonical_manifest = fs::canonicalize(&manifest_path).with_context(|| {
        format!(
            "project manifest not found at '{}'",
            manifest_path.display()
        )
    })?;
    let content = fs::read_to_string(&canonical_manifest).with_context(|| {
        format!(
            "failed to read project manifest '{}'",
            canonical_manifest.display()
        )
    })?;
    let parsed = parse_manifest(&content).with_context(|| {
        format!(
            "failed to parse project manifest '{}'",
            canonical_manifest.display()
        )
    })?;

    let root_dir = canonical_manifest
        .parent()
        .context("project manifest has no parent directory")?
        .to_path_buf();
    let assets_dir = root_dir.join(&parsed.project.assets_dir);
    let scenes_dir = root_dir.join(&parsed.project.scenes_dir);
    let scripts_dir = root_dir.join(&parsed.project.scripts_dir);

    Ok(ProjectSummary {
        name: parsed.project.name,
        id: parsed.project.id,
        version: parsed.project.version,
        default_mode: parsed.project.startup.default_mode,
        startup_scene: parsed.project.startup.startup_scene,
        root_dir: root_dir.display().to_string(),
        manifest_path: canonical_manifest.display().to_string(),
        assets_dir: assets_dir.display().to_string(),
        scenes_dir: scenes_dir.display().to_string(),
        scripts_dir: scripts_dir.display().to_string(),
        scenes: Vec::new(),
    })
}

/// Loads `project.toml` and discovers all `.level.ron` scene files in the project's scenes directory.
pub fn load_project_summary(path: &Path) -> anyhow::Result<ProjectSummary> {
    let mut summary = load_project_manifest_only(path)?;
    let root_dir = PathBuf::from(&summary.root_dir);
    let scenes_dir = PathBuf::from(&summary.scenes_dir);
    collect_level_files(&root_dir, &scenes_dir, &mut summary.scenes);
    summary
        .scenes
        .sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    Ok(summary)
}

fn parse_manifest(content: &str) -> anyhow::Result<RawManifest> {
    let parsed: RawManifest = toml::from_str(content)?;
    anyhow::ensure!(
        parsed.schema_version == SUPPORTED_MANIFEST_VERSION,
        "unsupported schema_version {} (expected {SUPPORTED_MANIFEST_VERSION})",
        parsed.schema_version
    );
    anyhow::ensure!(
        !parsed.project.name.trim().is_empty(),
        "project.name must not be empty"
    );
    Ok(parsed)
}

fn collect_level_files(root_dir: &Path, dir: &Path, out: &mut Vec<SceneFileEntry>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if file_type.is_dir() {
            collect_level_files(root_dir, &path, out);
        } else if (file_type.is_file() || (file_type.is_symlink() && path.is_file()))
            && let Some(file_name) = path.file_name().and_then(|s| s.to_str())
            && file_name.ends_with(".level.ron")
        {
            let relative = path
                .strip_prefix(root_dir)
                .unwrap_or(&path)
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let display_name = file_name
                .strip_suffix(".level.ron")
                .unwrap_or(file_name)
                .to_owned();
            out.push(SceneFileEntry {
                name: display_name,
                relative_path: relative,
                absolute_path: path.display().to_string(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_engine_root_and_sample_projects() {
        let root = discover_engine_root().expect("engine root must be discovered");
        assert!(is_engine_root(&root));
        assert_eq!(discover_engine_root_uncached(), Some(root));

        let samples = list_sample_projects();
        assert!(
            samples.len() >= 3,
            "expected at least 3 sample projects, found {}",
            samples.len()
        );
        assert_eq!(samples[0].name, "Sandbox 3D");
        assert_eq!(samples[1].name, "Sandbox 2D");
        assert!(
            samples.iter().all(|s| s.scenes.is_empty()),
            "list_sample_projects should load manifests only without walking scenes/"
        );
    }

    #[test]
    fn loads_sandbox_3d_and_2d_summaries_with_scenes() {
        let root = discover_engine_root().expect("engine root must be discovered");
        let sandbox_3d =
            load_project_summary(&root.join("samples/sandbox_3d")).expect("sandbox_3d should load");
        assert_eq!(sandbox_3d.default_mode, "3d");
        assert!(sandbox_3d
            .scenes
            .iter()
            .any(|s| s.relative_path == "scenes/main.level.ron"));

        let sandbox_2d =
            load_project_summary(&root.join("samples/sandbox_2d")).expect("sandbox_2d should load");
        assert_eq!(sandbox_2d.default_mode, "2d");
        assert!(sandbox_2d
            .scenes
            .iter()
            .any(|s| s.relative_path == "scenes/main.level.ron"));
    }

    #[test]
    fn load_project_manifest_only_skips_scenes_walk_while_summary_collects_them() {
        let tmp = tempfile::tempdir().expect("tempdir should create");
        let root = tmp.path();
        fs::create_dir_all(root.join("scenes/nested")).unwrap();
        fs::write(
            root.join("project.toml"),
            "schema_version = 1\n[project]\nname = \"Fast Project\"\ndefault_mode = \"3d\"\nstartup_scene = \"scenes/main.level.ron\"\n",
        )
        .unwrap();
        fs::write(root.join("scenes/main.level.ron"), "()").unwrap();
        fs::write(root.join("scenes/nested/arena.level.ron"), "()").unwrap();
        fs::write(root.join("scenes/notes.txt"), "ignored").unwrap();

        #[cfg(unix)]
        {
            // Symlink cycle inside scenes/ must not cause infinite recursion in collect_level_files.
            std::os::unix::fs::symlink(root.join("scenes"), root.join("scenes/nested/loop"))
                .unwrap();
        }

        let manifest_only = load_project_manifest_only(root).expect("manifest-only load");
        assert_eq!(manifest_only.name, "Fast Project");
        assert!(
            manifest_only.scenes.is_empty(),
            "manifest-only load must not walk scenes/"
        );

        let full = load_project_summary(root).expect("full summary load");
        assert_eq!(full.name, manifest_only.name);
        assert_eq!(full.root_dir, manifest_only.root_dir);
        assert_eq!(full.manifest_path, manifest_only.manifest_path);
        assert_eq!(full.assets_dir, manifest_only.assets_dir);
        assert_eq!(full.scenes_dir, manifest_only.scenes_dir);
        assert_eq!(full.scripts_dir, manifest_only.scripts_dir);

        let rel_paths: Vec<&str> = full.scenes.iter().map(|s| s.relative_path.as_str()).collect();
        assert_eq!(
            rel_paths,
            vec!["scenes/main.level.ron", "scenes/nested/arena.level.ron"]
        );
    }
}
