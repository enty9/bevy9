use bevy_app::AppExit;
use clap::Parser;
use engine_runtime::{build_app_with_plugins, RuntimeCli};

fn main() -> anyhow::Result<AppExit> {
    Ok(build_app_with_plugins(
        &RuntimeCli::parse(),
        Default::default(),
        &[&plugin_demo::Demo],
    )?
    .run())
}
