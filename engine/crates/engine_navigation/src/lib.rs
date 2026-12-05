//! Opt-in navigation surfaces shared by the editor host and the standalone player.

pub mod agent;
pub mod behavior;
mod loader;
mod mesh;

use bevy_app::{App, FixedUpdate, Plugin, PostUpdate, Update};
use bevy_asset::{AssetApp, AssetServer, Assets, Handle};
use bevy_color::Color;
use bevy_ecs::prelude::*;
use bevy_gizmos::{config::GizmoConfigStore, gizmos::Gizmos};
use bevy_reflect::{std_traits::ReflectDefault, Reflect};
use bevy_transform::{
    components::{GlobalTransform, Transform},
    TransformSystems,
};
use engine_core::AssetUuid;

pub use agent::{MotionStatus, NavAgent, NavAgentState};
pub use behavior::{BehaviorTrace, BehaviorTree, TreeStatus};
pub use mesh::{BakeError, NavMesh};

/// Fixed gameplay tick gated by the editor's Play/Pause/Step state.
#[derive(SystemSet, Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct NavigationSystems;

/// A local-space `.nav.ron` surface. The UUID survives renames and scene round trips;
/// the transient handle is resolved on the next update when navigation is enabled.
#[derive(Component, Default, Reflect, Debug)]
#[reflect(Component, Default)]
#[require(Transform)]
pub struct NavSurface {
    /// UUID of the navigation asset, selectable in the inspector.
    pub asset: Option<AssetUuid>,
    /// Draw triangle boundaries in the editor viewport, including during PIE.
    pub show_mesh: bool,
    #[reflect(ignore)]
    handle: Option<Handle<NavMesh>>,
}

impl NavSurface {
    /// Returns the loaded mesh once baking has completed. Convert world points
    /// with the inverse of the entity's global transform before querying it.
    pub fn mesh<'a>(&self, meshes: &'a Assets<NavMesh>) -> Option<&'a NavMesh> {
        meshes.get(self.handle.as_ref()?)
    }
}

/// Installs the asset loader and resolves scene surfaces. Only the editor needs gizmos.
pub struct EngineNavigationPlugin {
    /// Install viewport mesh visualization if a gizmo renderer is present.
    pub editor: bool,
}

impl Plugin for EngineNavigationPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<NavSurface>()
            .register_type::<NavAgent>()
            .register_type::<NavAgentState>()
            .register_type::<BehaviorTree>()
            .register_type::<BehaviorTrace>()
            .init_asset::<behavior::Program>()
            .init_asset_loader::<behavior::TreeLoader>()
            .init_asset::<NavMesh>()
            .init_asset_loader::<loader::NavLoader>()
            .add_systems(Update, (bind_surfaces, behavior::bind_trees))
            .configure_sets(
                FixedUpdate,
                NavigationSystems.in_set(engine_core::schedule::EngineFixedSet::Gameplay),
            )
            .add_systems(
                FixedUpdate,
                (behavior::tick_trees, agent::move_agents)
                    .chain()
                    .in_set(NavigationSystems),
            );
        if self.editor {
            app.add_systems(
                PostUpdate,
                draw_meshes
                    .after(TransformSystems::Propagate)
                    .run_if(resource_exists::<GizmoConfigStore>),
            );
        }
    }
}

fn bind_surfaces(
    server: Res<AssetServer>,
    mut surfaces: Query<&mut NavSurface, Changed<NavSurface>>,
) {
    for mut surface in &mut surfaces {
        let handle = surface
            .asset
            .map(|id| server.load(format!("uuid://{id}.nav.ron")));
        surface.bypass_change_detection().handle = handle;
    }
}

fn draw_meshes(
    meshes: Res<Assets<NavMesh>>,
    surfaces: Query<(&NavSurface, &GlobalTransform)>,
    mut gizmos: Gizmos,
) {
    for (surface, transform) in &surfaces {
        if !surface.show_mesh {
            continue;
        }
        let Some(mesh) = surface.mesh(&meshes) else {
            continue;
        };
        for triangle in mesh.triangles() {
            let [a, b, c] = triangle.map(|p| transform.transform_point(p));
            gizmos.linestrip([a, b, c, a], Color::srgb(0.1, 0.9, 0.6));
        }
    }
}
