fn main() -> anyhow::Result<bevy_app::AppExit> {
    engine_player::cli::run(&[&plugin_demo::Demo])
}
