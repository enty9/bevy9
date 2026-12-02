//! Launches a standalone game package, by default next to this executable.

use std::path::PathBuf;

use anyhow::Context;
use bevy::app::AppExit;
use clap::Parser;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Directory containing project.toml and game.pak (defaults to the executable directory).
    #[arg(long)]
    package: Option<PathBuf>,
    /// Run simulation without a window, graphics device or audio device.
    #[arg(long)]
    headless: bool,
    /// Exit after this many updates (for automated smoke tests).
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    max_frames: Option<u32>,
}

/// Run a project player using the standard `--package`, `--headless` and `--max-frames` flags.
pub fn run(plugins: &[&dyn engine_sdk::EnginePlugin]) -> anyhow::Result<AppExit> {
    let args = Cli::parse();
    let dir = match args.package {
        Some(path) => path,
        None => std::env::current_exe()?
            .parent()
            .context("missing executable directory")?
            .to_owned(),
    };
    let mut app = crate::build_game_with_plugins(&dir, args.headless, args.max_frames, plugins)?;
    Ok(app.run())
}
