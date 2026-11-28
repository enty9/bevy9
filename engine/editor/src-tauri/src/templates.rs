use std::{fs, path::Path};

use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use uuid::Uuid;

use crate::project::{load_project_summary, ProjectSummary};

#[derive(Clone, Copy, Deserialize)]
pub(crate) enum ProjectTemplate {
    #[serde(rename = "2d")]
    TwoD,
    #[serde(rename = "3d")]
    ThreeD,
    #[serde(rename = "hybrid")]
    Hybrid,
}

impl ProjectTemplate {
    fn files(self) -> (&'static str, &'static str) {
        macro_rules! files {
            ($dir:literal) => {
                (
                    include_str!(concat!("../../../templates/", $dir, "/project.toml")),
                    include_str!(concat!(
                        "../../../templates/",
                        $dir,
                        "/scenes/main.level.ron"
                    )),
                )
            };
        }
        match self {
            Self::TwoD => files!("template_2d"),
            Self::ThreeD => files!("template_3d"),
            Self::Hybrid => files!("template_hybrid"),
        }
    }
}

pub(crate) fn create(
    parent: &Path,
    name: &str,
    template: ProjectTemplate,
) -> Result<ProjectSummary> {
    let name = name.trim();
    ensure!(
        !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || " -_".contains(c)),
        "Use letters, numbers, spaces, hyphens or underscores for the project folder name"
    );
    ensure!(
        parent.is_absolute() && parent.is_dir(),
        "Select an existing parent directory"
    );
    let root = parent.join(name);
    let (manifest, scene) = template.files();
    let mut manifest: toml::Value = toml::from_str(manifest)?;
    let project = manifest["project"]
        .as_table_mut()
        .context("Invalid template metadata")?;
    project.insert("name".into(), name.into());
    project.insert("id".into(), Uuid::new_v4().to_string().into());
    manifest["window"]["title"] = name.into();
    let manifest = toml::to_string_pretty(&manifest)?;

    // Claim a *new* directory. In particular, even an existing empty directory
    // (or a symlink to one) isn't ours to populate or clean up on failure.
    fs::create_dir(&root)
        .with_context(|| format!("Cannot create project folder '{}'", root.display()))?;
    let result = (|| -> Result<ProjectSummary> {
        for directory in ["assets", "scenes", "scripts"] {
            fs::create_dir(root.join(directory))?;
        }
        fs::write(root.join("scenes/main.level.ron"), scene)?;
        fs::write(root.join("project.toml"), manifest)?;
        load_project_summary(&root)
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&root);
    }
    result.with_context(|| format!("Cannot initialize project '{}'", root.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn creates_independent_projects_with_discoverable_startup_scenes() {
        let parent = tempfile::tempdir().unwrap();
        let mut ids = HashSet::new();
        for (template, mode) in [
            (ProjectTemplate::TwoD, "2d"),
            (ProjectTemplate::ThreeD, "3d"),
            (ProjectTemplate::Hybrid, "hybrid"),
            (ProjectTemplate::Hybrid, "hybrid"),
        ] {
            let name = format!("Моя игра {}", ids.len());
            let project = create(parent.path(), &name, template).unwrap();
            assert_eq!(project.name, name);
            assert_eq!(project.default_mode, mode);
            assert!(ids.insert(Uuid::parse_str(&project.id).unwrap()));
            assert_eq!(project.scenes[0].relative_path, project.startup_scene);
            assert!(
                Path::new(&project.assets_dir).is_dir() && Path::new(&project.scripts_dir).is_dir()
            );
        }
    }

    #[test]
    fn refuses_paths_and_existing_projects_without_touching_them() {
        let parent = tempfile::tempdir().unwrap();
        for bad in ["", "..", "../game", "/tmp/game", r"C:\game", "a/b"] {
            assert!(create(parent.path(), bad, ProjectTemplate::TwoD).is_err());
        }
        let root = parent.path().join("Game");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("project.toml"), "existing content").unwrap();
        assert!(create(parent.path(), "Game", ProjectTemplate::ThreeD).is_err());
        assert_eq!(
            fs::read_to_string(root.join("project.toml")).unwrap(),
            "existing content"
        );
    }
}
