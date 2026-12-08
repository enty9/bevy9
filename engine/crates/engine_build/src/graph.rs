use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
};

use anyhow::{bail, ensure, Context, Result};
use engine_assets::{pak::package_key, AssetMetaFile, CURRENT_META_VERSION};
use engine_core::{AssetUuid, ProjectManifest};
use engine_scripting::RhaiBackend;
use rhai::{ASTNode, Expr, OptimizationLevel};
use walkdir::WalkDir;

/// Reachable package keys and their dependencies, sorted for reproducible output.
#[derive(Debug)]
pub struct BuildPlan {
    /// Canonical project root. File keys in `dependencies` are relative to this path.
    pub root: PathBuf,
    /// Includes required `.b9meta` and Bevy `.meta` companions as leaf nodes.
    pub dependencies: BTreeMap<String, BTreeSet<String>>,
    /// Number of scripts syntax-checked (including unused project scripts).
    pub scripts_checked: usize,
}

#[derive(Default)]
struct Catalog {
    assets_dir: String,
    files: BTreeSet<String>,
    ids: BTreeMap<AssetUuid, String>,
    meta: BTreeMap<String, AssetMetaFile>,
    scripts: BTreeMap<String, BTreeSet<String>>,
}

/// Checks all project scripts with the runtime Rhai compiler, then computes the transitive
/// closure from the startup scene, input map and optional explicit project-relative roots.
pub fn plan(project: &Path, include: &[String]) -> Result<BuildPlan> {
    let root = project
        .canonicalize()
        .with_context(|| format!("opening project {}", project.display()))?;
    ensure!(
        root.join("project.toml").symlink_metadata()?.is_file(),
        "expected a regular project.toml"
    );
    let (manifest, paths) = ProjectManifest::load_from_dir(&root)?;
    let mut catalog = Catalog {
        assets_dir: package_key(Path::new(&manifest.project.assets_dir))?,
        ..Default::default()
    };
    // The editor saves new prefabs under <project>/prefabs by default, outside assets/.
    for dir in [
        &paths.assets_dir,
        &paths.scripts_dir,
        &paths.scenes_dir,
        &root.join("prefabs"),
    ] {
        if !dir.try_exists()? {
            continue;
        }
        ensure!(
            dir.canonicalize()?.starts_with(&root),
            "content directory outside project: {}",
            dir.display()
        );
        for entry in WalkDir::new(dir)
            .follow_root_links(false)
            .into_iter()
            .filter_entry(|e| {
                e.depth() == 0
                    || e.file_name().to_str().is_none_or(|s| {
                        !s.starts_with('.')
                            && !matches!(s, "imported_assets" | "target" | "node_modules")
                    })
            })
        {
            let entry = entry?;
            if entry.file_type().is_file() {
                catalog
                    .files
                    .insert(package_key(entry.path().strip_prefix(&root)?)?);
            }
        }
    }
    let scene = package_key(Path::new(&manifest.project.startup_scene))?;
    let mut pending = BTreeSet::from([scene]);
    if let Some(mapping) = &manifest.project.input_mapping {
        pending.insert(catalog.asset_key(mapping)?);
    }
    for extra in include {
        pending.insert(package_key(Path::new(extra))?);
    }
    // Explicit roots may live outside the standard content directories.
    for key in &pending {
        let path = root.join(key);
        ensure!(
            path.is_file() && path.canonicalize()?.starts_with(&root),
            "missing or external build root: {key}"
        );
        catalog.files.insert(key.clone());
    }

    let mut compiler = RhaiBackend::default();
    // Walk original expressions (also inside function bodies, arrays and maps).
    compiler
        .engine_mut()
        .set_optimization_level(OptimizationLevel::None);
    for key in &catalog.files {
        if key.ends_with(".rhai") {
            let source =
                fs::read_to_string(root.join(key)).with_context(|| format!("reading {key}"))?;
            let ast = compiler
                .engine()
                .compile(source)
                .with_context(|| format!("compiling {key}"))?;
            let mut literals = BTreeSet::new();
            ast.walk(&mut |nodes| {
                if let Some(ASTNode::Expr(Expr::StringConstant(s, _))) = nodes.last() {
                    literals.insert(s.to_string());
                }
                true
            });
            catalog.scripts.insert(key.clone(), literals);
        } else if let Some(owner) = key.strip_suffix(".b9meta") {
            let meta: AssetMetaFile = ron::de::from_bytes(&fs::read(root.join(key))?)
                .with_context(|| format!("reading {key}"))?;
            ensure!(
                meta.schema_version == CURRENT_META_VERSION,
                "unsupported sidecar version: {key}"
            );
            if let Some(previous) = catalog.ids.insert(meta.uuid, owner.into()) {
                bail!("duplicate asset UUID {}: {previous} and {owner}", meta.uuid);
            }
            catalog.meta.insert(owner.into(), meta);
        }
    }
    let mut graph = BTreeMap::new();
    while let Some(key) = pending.pop_first() {
        if graph.contains_key(&key) {
            continue;
        }
        let deps = catalog
            .edges(&root, &key)
            .with_context(|| format!("dependencies of {key}"))?;
        for dep in &deps {
            ensure!(
                catalog.files.contains(dep),
                "{key}: missing dependency '{dep}'"
            );
        }
        pending.extend(deps.iter().filter(|d| !graph.contains_key(*d)).cloned());
        graph.insert(key, deps);
    }
    Ok(BuildPlan {
        root,
        dependencies: graph,
        scripts_checked: catalog.scripts.len(),
    })
}

impl Catalog {
    fn asset_key(&self, rel: &str) -> Result<String> {
        Ok(package_key(
            &Path::new(&self.assets_dir).join(package_key(Path::new(rel))?),
        )?)
    }

    fn uuid(&self, id: AssetUuid) -> Result<String> {
        self.ids
            .get(&id)
            .cloned()
            .with_context(|| format!("missing asset UUID {id}"))
    }

    fn edges(&self, root: &Path, key: &str) -> Result<BTreeSet<String>> {
        let mut out = BTreeSet::new();
        if key.ends_with(".b9meta") || key.ends_with(".meta") {
            return Ok(out);
        }
        if let Some(meta) = self.meta.get(key) {
            out.insert(format!("{key}.b9meta"));
            for id in &meta.dependencies {
                out.insert(self.uuid(*id)?);
            }
        }
        let bevy_meta = format!("{key}.meta");
        if self.files.contains(&bevy_meta) {
            out.insert(bevy_meta);
        }
        if key.ends_with(".ron") {
            let data: ron::Value = ron::de::from_bytes(&fs::read(root.join(key))?)?;
            self.ron_refs(&data, "", &mut out)?;
        } else if let Some(strings) = self.scripts.get(key) {
            for s in strings {
                self.literal(s, "", &mut out)?;
            }
        } else if matches!(
            Path::new(key).extension().and_then(|s| s.to_str()),
            Some("gltf" | "glb")
        ) {
            let model = gltf::Gltf::open(root.join(key))?;
            let buffers = model.buffers().filter_map(|b| match b.source() {
                gltf::buffer::Source::Uri(s) => Some(s),
                _ => None,
            });
            let images = model.images().filter_map(|i| match i.source() {
                gltf::image::Source::Uri { uri, .. } => Some(uri),
                _ => None,
            });
            for uri in buffers.chain(images).filter(|u| !u.starts_with("data:")) {
                let decoded = percent_encoding::percent_decode_str(uri).decode_utf8()?;
                let mut path = Path::new(key).parent().unwrap_or(Path::new("")).to_owned();
                for part in Path::new(decoded.as_ref()).components() {
                    match part {
                        Component::CurDir => (),
                        Component::Normal(s) => path.push(s),
                        Component::ParentDir if path.pop() => (),
                        _ => bail!("external glTF URI '{uri}'"),
                    }
                }
                ensure!(
                    path.starts_with(&self.assets_dir),
                    "glTF URI outside asset source: {uri}"
                );
                out.insert(package_key(&path)?);
            }
        }
        Ok(out)
    }

    fn ron_refs(&self, v: &ron::Value, field: &str, out: &mut BTreeSet<String>) -> Result<()> {
        use ron::Value;
        match v {
            Value::Map(m) => {
                for (key, value) in m.iter() {
                    self.ron_refs(
                        value,
                        match key {
                            Value::String(s) => s,
                            _ => "",
                        },
                        out,
                    )?;
                }
            }
            Value::Seq(seq) => {
                for value in seq {
                    self.ron_refs(value, field, out)?;
                }
            }
            Value::Option(Some(value)) => self.ron_refs(value, field, out)?,
            Value::String(s) => self.literal(s, field, out)?,
            _ => (),
        }
        Ok(())
    }

    fn literal(&self, s: &str, field: &str, out: &mut BTreeSet<String>) -> Result<()> {
        let path = s.split('#').next().unwrap_or(s);
        if let Some(token) = path.strip_prefix("uuid://") {
            let id = AssetUuid::parse_str(token.split('.').next().unwrap_or(token))?;
            out.insert(self.uuid(id)?);
        } else if let Ok(id) = AssetUuid::parse_str(path) {
            if let Some(key) = self.ids.get(&id) {
                out.insert(key.clone());
            } else if matches!(
                field,
                "asset"
                    | "script"
                    | "texture"
                    | "base_color_texture"
                    | "tileset_texture"
                    | "clip"
                    | "prefab_uuid"
                    | "effect_uuid"
                    | "normal_map"
                    | "albedo_texture"
                    | "level"
                    | "partition"
                    | "net_config"
                    | "player_prefab"
            ) {
                bail!("{field}: missing asset UUID {id}");
            }
            // Entity GUIDs in serialized worlds are not asset IDs.
        } else if !path.is_empty() && !path.starts_with("embedded://") {
            if let Ok(asset) = self.asset_key(path)
                && self.files.contains(&asset)
            {
                out.insert(asset);
            } else if self.files.contains(path) {
                out.insert(path.into());
            } else if matches!(field, "prefab_path" | "graph_path" | "effect_path")
                || matches!(
                    Path::new(path).extension().and_then(|s| s.to_str()),
                    Some(
                        "rhai"
                            | "ron"
                            | "glb"
                            | "gltf"
                            | "png"
                            | "jpg"
                            | "jpeg"
                            | "webp"
                            | "bmp"
                            | "tga"
                            | "wav"
                            | "ogg"
                            | "mp3"
                            | "flac"
                    )
                )
            {
                bail!("unresolved content path '{path}'");
            }
        }
        Ok(())
    }
}
