//! Command-line frontend for the offline exporter.

use clap::Parser;
use engine_build::{export, BuildOptions, BuildProfile};
use std::path::PathBuf;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Project directory containing project.toml.
    #[arg(long)]
    project: PathBuf,
    /// New or empty game output directory.
    #[arg(long)]
    output: PathBuf,
    /// Use an already-built engine_player (otherwise Cargo builds it).
    #[arg(long, conflicts_with = "target")]
    player: Option<PathBuf>,
    /// Player build profile.
    #[arg(long, value_enum, default_value_t=BuildProfile::Debug)]
    profile: BuildProfile,
    /// Cargo target triple; defaults to the host.
    #[arg(long)]
    target: Option<String>,
    /// Additional project-relative asset root; repeat for dynamic references.
    #[arg(long)]
    include: Vec<String>,
}

fn main() -> anyhow::Result<()> {
    let Cli {
        project,
        output,
        player,
        profile,
        target,
        include,
    } = Cli::parse();
    let report = export(
        &BuildOptions {
            project,
            output,
            player,
            profile,
            target,
            include,
        },
        |stage| eprintln!("{stage:?}"),
    )?;
    println!(
        "Exported {} ({} packed files, {} scripts checked)",
        report.executable.display(),
        report.packed_files,
        report.scripts_checked
    );
    Ok(())
}
