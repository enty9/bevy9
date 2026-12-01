//! Keep offline cooking in the engine workspace, out of the webview and the running Engine Host.

use std::{
    io::{self, BufRead, BufReader},
    path::PathBuf,
    process::{Command, Stdio},
    sync::Mutex,
    thread,
};

use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use tauri::ipc::Channel;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Profile {
    Debug,
    Release,
}

#[tauri::command]
pub(crate) async fn export_game(
    project: PathBuf,
    output: PathBuf,
    profile: Profile,
    run: bool,
    on_log: Channel<String>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        build(project, output, profile, run, |line| {
            let _ = on_log.send(line);
        })
    })
    .await
    .map_err(|err| format!("Joining export task: {err}"))?
    .map_err(|err| format!("{err:#}"))
}

fn build(
    project: PathBuf,
    output: PathBuf,
    profile: Profile,
    run: bool,
    mut log: impl FnMut(String),
) -> Result<()> {
    static EXPORT: Mutex<()> = Mutex::new(());
    let _guard = EXPORT
        .try_lock()
        .map_err(|_| anyhow::anyhow!("An export is already running"))?;
    ensure!(
        project.is_absolute() && output.is_absolute(),
        "Select absolute project and output directories"
    );
    let workspace = crate::project::discover_engine_root()
        .context("Engine workspace not found; set BEVY9_ENGINE_DIR")?;
    let profile = match profile {
        Profile::Debug => "debug",
        Profile::Release => "release",
    };

    // One pipe preserves progress and diagnostics in order, including Cargo startup errors.
    let (reader, writer) = io::pipe()?;
    let mut child = Command::new("cargo")
        .current_dir(workspace)
        .args([
            "run",
            "--locked",
            "--color",
            "never",
            "-p",
            "engine_build",
            "--",
            "--project",
        ])
        .arg(project)
        .arg("--output")
        .arg(&output)
        .args(["--profile", profile])
        .stdin(Stdio::null())
        .stdout(writer.try_clone()?)
        .stderr(writer)
        .spawn()
        .context("Starting Cargo for engine_build")?;
    let read_result = BufReader::new(reader)
        .lines()
        .try_for_each(|line| line.map(&mut log));
    let status = child.wait().context("Waiting for engine_build")?;
    read_result.context("Reading export log")?;
    ensure!(status.success(), "Export failed ({status}); see build log");

    if run {
        let exe = output.join(format!("engine_player{}", std::env::consts::EXE_SUFFIX));
        let mut game = Command::new(&exe)
            .current_dir(&output)
            .stdin(Stdio::null())
            .spawn()
            .with_context(|| format!("Export succeeded, but could not launch {}", exe.display()))?;
        // The standalone game can outlive both this command and the editor.
        thread::spawn(move || {
            let _ = game.wait();
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::templates::{create, ProjectTemplate};

    #[test]
    #[ignore = "builds engine_build and engine_player in the engine workspace"]
    fn hub_project_exports_with_live_diagnostics() {
        let temp = tempfile::tempdir().unwrap();
        let project = create(temp.path(), "Моя игра", ProjectTemplate::Hybrid).unwrap();
        let root = PathBuf::from(project.root_dir);
        let output = temp.path().join("Game Export");
        let mut lines = Vec::new();
        build(
            root.clone(),
            output.clone(),
            Profile::Debug,
            false,
            |line| lines.push(line),
        )
        .unwrap();
        assert!(lines.iter().any(|line| line.starts_with("Packing ")));
        assert!(lines.iter().any(|line| line.starts_with("Exported ")));

        // A failed Build & Run should surface the exporter diagnostic in the same log.
        lines.clear();
        assert!(
            build(root.clone(), output.clone(), Profile::Debug, true, |line| {
                lines.push(line);
            })
            .is_err()
        );
        assert!(lines.iter().any(|line| line.contains("not empty")));

        // Remove the authoring project, then start the exported game from an unrelated cwd.
        std::fs::remove_dir_all(&root).unwrap();
        let exe = output.join(format!("engine_player{}", std::env::consts::EXE_SUFFIX));
        let game = Command::new(exe)
            .current_dir(temp.path())
            .args(["--headless", "--max-frames", "5"])
            .output()
            .unwrap();
        assert!(
            game.status.success(),
            "{}",
            String::from_utf8_lossy(&game.stderr)
        );
    }
}
