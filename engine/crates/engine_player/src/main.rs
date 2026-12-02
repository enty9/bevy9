//! Standalone game player.

fn main() -> anyhow::Result<bevy::app::AppExit> {
    engine_player::cli::run(&[])
}
