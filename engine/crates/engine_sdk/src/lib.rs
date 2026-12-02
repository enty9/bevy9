//! Compile-time extension points shared by a project's editor host and player.

mod editor;

pub use bevy_app::App;
pub use editor::{EditorExtensions, RangeSchema};
pub use rhai;

use bevy_ecs::component::Component;
use bevy_reflect::GetTypeRegistration;
use engine_scene::SceneSerializationFilter;
use engine_scripting::{ScriptRuntime, ScriptSandboxConfig};

/// A project links the same plugin into both binaries. Game registrations run before
/// startup scene deserialization; editor contributions run only in editor mode.
pub trait EnginePlugin {
    /// Install systems, resources and asset loaders using Bevy's normal `App` APIs.
    fn build(&self, app: &mut App);

    /// Register project functions on the sandboxed engine used to compile and run scripts.
    fn register_rhai(&self, _engine: &mut rhai::Engine) {}

    /// Expose read-only BRP queries, dock tabs and inspector field schemas.
    fn register_editor(&self, _editor: &mut EditorExtensions) -> anyhow::Result<()> {
        Ok(())
    }
}

/// Register a `#[reflect(Component)]` type for BRP inspection, levels, prefabs and PIE.
pub fn register_scene_component<T: Component + GetTypeRegistration>(app: &mut App) {
    app.register_type::<T>();
    app.world_mut()
        .resource_mut::<SceneSerializationFilter>()
        .allow::<T>();
}

/// Used by host bootstrappers after scene/asset setup, before installing the scripting plugin.
pub fn install(app: &mut App, plugins: &[&dyn EnginePlugin], editor: bool) -> anyhow::Result<()> {
    if plugins.is_empty() {
        return Ok(());
    }
    for plugin in plugins {
        plugin.build(app);
    }
    let sandbox = app
        .world_mut()
        .get_resource_or_init::<ScriptSandboxConfig>()
        .clone();
    app.insert_resource(ScriptRuntime::with_rhai(sandbox, |engine| {
        for plugin in plugins {
            plugin.register_rhai(engine);
        }
    }));
    if editor {
        let mut extensions = EditorExtensions::default();
        for plugin in plugins {
            plugin.register_editor(&mut extensions)?;
        }
        app.insert_resource(extensions);
    }
    Ok(())
}
