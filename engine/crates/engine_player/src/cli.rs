//! Launches a standalone game package, by default next to this executable.

use std::path::PathBuf;

use anyhow::Context;
use bevy::app::AppExit;
use clap::{Parser, ValueEnum};

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
enum NetRoleArg {
    Offline,
    Server,
    Client,
    ListenServer,
}

impl From<NetRoleArg> for engine_net::NetRole {
    fn from(value: NetRoleArg) -> Self {
        match value {
            NetRoleArg::Offline => Self::Offline,
            NetRoleArg::Server => Self::Server,
            NetRoleArg::Client => Self::Client,
            NetRoleArg::ListenServer => Self::ListenServer,
        }
    }
}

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
    /// Override network session role (`offline`, `server`, `client`, or `listen-server`).
    #[arg(long, value_enum)]
    net_role: Option<NetRoleArg>,
    /// Override UDP listen address for `server` / `listen-server` (e.g. `127.0.0.1:7777`).
    #[arg(long)]
    net_bind: Option<String>,
    /// Override server UDP address for `client` (e.g. `127.0.0.1:7777`).
    #[arg(long)]
    net_connect: Option<String>,
}

/// Run a project player using standard package, headless, and networking CLI flags.
pub fn run(plugins: &[&dyn engine_sdk::EnginePlugin]) -> anyhow::Result<AppExit> {
    let args = Cli::parse();
    let dir = match args.package {
        Some(path) => path,
        None => std::env::current_exe()?
            .parent()
            .context("missing executable directory")?
            .to_owned(),
    };
    let net_override = crate::NetLaunchOverride {
        role: args.net_role.map(Into::into),
        bind_address: args.net_bind,
        connect_address: args.net_connect,
    };
    let mut app = crate::build_game_with_options(
        &dir,
        args.headless,
        args.max_frames,
        plugins,
        &net_override,
    )?;
    Ok(app.run())
}
