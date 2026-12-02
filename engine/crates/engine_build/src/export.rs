use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{ensure, Context, Result};
use engine_assets::pak::{Compression, PakWriter};

/// Cargo profile used when compiling the player.
#[derive(Clone, Copy, Debug, Default, clap::ValueEnum)]
pub enum BuildProfile {
    /// Development binary.
    #[default]
    Debug,
    /// Optimized binary.
    Release,
}

/// Inputs shared by the command line and editor builds.
pub struct BuildOptions {
    /// Directory containing `project.toml`.
    pub project: PathBuf,
    /// New or empty output directory; existing files are never removed.
    pub output: PathBuf,
    /// Optional prebuilt player for the target platform.
    pub player: Option<PathBuf>,
    /// Cargo profile for source builds.
    pub profile: BuildProfile,
    /// Optional target triple for Cargo (default: host platform).
    pub target: Option<String>,
    /// Additional project-relative roots, e.g. assets addressed by computed script paths.
    pub include: Vec<String>,
}

/// Synchronous progress events suitable for editor status and logs.
#[derive(Debug)]
pub enum BuildProgress<'a> {
    /// Indexing and validating scripts.
    Planning,
    /// Processing reachable content.
    Cooking {
        /// Number of input files.
        files: usize,
    },
    /// Locating or compiling the executable.
    Player,
    /// Writing a package member.
    Packing {
        /// One-based index.
        current: usize,
        /// Total members.
        total: usize,
        /// Project-relative path.
        key: &'a str,
    },
}

/// Published artifacts and summary statistics.
#[derive(Debug)]
pub struct BuildReport {
    /// Full path to the exported executable.
    pub executable: PathBuf,
    /// Number of files in `game.pak`.
    pub packed_files: usize,
    /// Total scripts validated in this project.
    pub scripts_checked: usize,
}

fn build_player(options: &BuildOptions, root: &Path) -> Result<PathBuf> {
    if let Some(player) = &options.player {
        ensure!(
            options.target.is_none(),
            "specify either a prebuilt player or a Cargo target"
        );
        ensure!(
            player.is_file(),
            "player executable not found: {}",
            player.display()
        );
        return Ok(player.clone());
    }
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut cmd = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    cmd.current_dir(workspace).args([
        "build",
        "--locked",
        "--message-format=json-render-diagnostics",
    ]);
    let project_crate = root.join("rust_game/Cargo.toml");
    let binary = if project_crate.try_exists()? {
        cmd.arg("--manifest-path").arg(project_crate).args([
            "--no-default-features",
            "--features",
            "player",
        ]);
        "game_player"
    } else {
        cmd.args(["-p", "engine_player"]);
        "engine_player"
    };
    cmd.arg("--bin").arg(binary);
    if matches!(options.profile, BuildProfile::Release) {
        cmd.arg("--release");
    }
    if let Some(target) = &options.target {
        cmd.arg("--target").arg(target);
    }
    let output = cmd
        .output()
        .context("starting Cargo for engine_player (or supply --player)")?;
    ensure!(
        output.status.success(),
        "engine_player compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    for line in output
        .stdout
        .split(|&c| c == b'\n')
        .filter(|l| !l.is_empty())
    {
        let msg: serde_json::Value = serde_json::from_slice(line)?;
        if msg["reason"] == "compiler-artifact"
            && msg["target"]["name"] == binary
            && let Some(path) = msg["executable"].as_str()
        {
            return Ok(path.into());
        }
    }
    anyhow::bail!("Cargo did not report a {binary} executable")
}

/// Cooks and packages a game. All work is staged; publication is a single sibling directory
/// rename, after every validation, player build, copy and archive write has succeeded.
pub fn export(
    options: &BuildOptions,
    mut progress: impl FnMut(BuildProgress<'_>),
) -> Result<BuildReport> {
    let output = std::path::absolute(&options.output)?;
    if output.try_exists()? {
        ensure!(
            output.symlink_metadata()?.is_dir() && fs::read_dir(&output)?.next().is_none(),
            "output directory is not empty or not a directory: {}",
            output.display()
        );
    }
    progress(BuildProgress::Planning);
    let plan = crate::plan(&options.project, &options.include)?;
    let parent = output
        .parent()
        .context("expected a game output directory")?;
    fs::create_dir_all(parent)?;
    let scratch = tempfile::tempdir()?;
    progress(BuildProgress::Cooking {
        files: plan.dependencies.len(),
    });
    let package = crate::cook::cook(&plan, scratch.path())?;
    progress(BuildProgress::Player);
    let player = build_player(options, &plan.root)?;
    let name = if player
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
    {
        "engine_player.exe"
    } else {
        "engine_player"
    };
    let stage = tempfile::Builder::new()
        .prefix(".bevy9-build-")
        .tempdir_in(parent)?;
    fs::copy(&player, stage.path().join(name))
        .with_context(|| format!("copying {}", player.display()))?;
    fs::copy(
        plan.root.join("project.toml"),
        stage.path().join("project.toml"),
    )?;
    let mut writer = PakWriter::new(fs::File::create(stage.path().join("game.pak"))?)?;
    let total = package.len();
    for (i, (key, path)) in package.into_iter().enumerate() {
        progress(BuildProgress::Packing {
            current: i + 1,
            total,
            key: &key,
        });
        writer
            .add(
                &key,
                &fs::read(path).with_context(|| format!("reading {key}"))?,
                Compression::Zlib,
            )
            .with_context(|| format!("packing {key}"))?;
    }
    drop(writer.finish()?);
    if output.exists() {
        fs::remove_dir(&output).context("output must still be an empty directory")?;
    }
    fs::rename(stage.path(), &output)
        .with_context(|| format!("publishing {}", output.display()))?;
    Ok(BuildReport {
        executable: output.join(name),
        packed_files: total,
        scripts_checked: plan.scripts_checked,
    })
}
