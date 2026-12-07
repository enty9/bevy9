//! Opt-in world partition streaming and floating-origin recentering for standalone games
//! and Play-In-Editor.

mod grid;
pub mod origin;

use std::{
    collections::BTreeMap,
    io,
    sync::Arc,
};

use bevy_app::{App, FixedUpdate, Plugin};
use bevy_asset::{
    io::Reader, Asset, AssetApp, AssetLoader, AssetServer, Assets, Handle, LoadContext,
};
use bevy_ecs::prelude::*;
use bevy_math::DVec3;
use bevy_reflect::{std_traits::ReflectDefault, Reflect, TypePath};
use bevy_transform::components::{GlobalTransform, Transform};
use engine_core::{schedule::EngineFixedSet, AssetUuid, WorldMode};
use engine_scene::{
    serialization::{spawn_sublevel, SceneCleared, SublevelMember},
    SceneSerializationFilter,
};
use engine_vfx::VfxOriginShift;
use grid::{Partition, PartitionLoader};

pub use origin::{
    compute_shift_delta, FloatingOrigin, FloatingOriginState, OriginPinned, OriginShifted,
    WorldOrigin,
};

/// A persistent player/camera whose world position selects resident sublevels.
#[derive(Component, Default, Reflect)]
#[reflect(Component, Default)]
#[require(Transform)]
pub struct StreamingSource {
    /// UUID of a `.partition.ron` asset. Overlapping sources share resident levels.
    pub partition: Option<AssetUuid>,
    #[reflect(ignore)]
    handle: Option<Handle<Partition>>,
}

impl StreamingSource {
    /// Creates a [`StreamingSource`] bound to `partition`.
    #[must_use]
    pub const fn with_partition(partition: AssetUuid) -> Self {
        Self {
            partition: Some(partition),
            handle: None,
        }
    }
}

/// Gated by the editor's Play/Pause/Step state.
#[derive(SystemSet, Debug, Clone, Copy, Hash, PartialEq, Eq)]
pub struct StreamingSystems;

/// Registers scene authoring types even with streaming disabled, so scenes round-trip.
pub struct EngineWorldPlugin {
    /// Install asset loaders, spatial streaming, and floating-origin recentering systems.
    pub enabled: bool,
}

impl Plugin for EngineWorldPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<DVec3>()
            .register_type::<WorldOrigin>()
            .register_type::<StreamingSource>()
            .register_type::<FloatingOrigin>()
            .register_type::<FloatingOriginState>()
            .register_type::<OriginPinned>()
            .init_resource::<WorldOrigin>();
        {
            let mut filter = app
                .world_mut()
                .get_resource_or_init::<SceneSerializationFilter>();
            filter.allow::<StreamingSource>();
            filter.allow::<FloatingOrigin>();
            filter.allow::<OriginPinned>();
        }
        app.add_observer(
            |_: On<SceneCleared>,
             mut origin: ResMut<WorldOrigin>,
             vfx_shift: Option<ResMut<VfxOriginShift>>| {
                *origin = WorldOrigin::default();
                if let Some(mut vfx_shift) = vfx_shift {
                    *vfx_shift = VfxOriginShift::default();
                }
            },
        );
        if self.enabled {
            if app.world().contains_resource::<AssetServer>() {
                app.init_asset::<Partition>()
                    .init_asset_loader::<PartitionLoader>()
                    .init_asset::<LevelText>()
                    .init_asset_loader::<LevelLoader>()
                    .init_resource::<StreamState>()
                    .add_observer(|_: On<SceneCleared>, mut state: ResMut<StreamState>| {
                        *state = StreamState::default();
                    })
                    .add_systems(
                        FixedUpdate,
                        (
                            origin::recenter_origin,
                            bind_sources,
                            select_levels,
                            reconcile,
                        )
                            .chain()
                            .in_set(StreamingSystems)
                            .in_set(EngineFixedSet::Gameplay),
                    );
            } else {
                app.add_systems(
                    FixedUpdate,
                    origin::recenter_origin
                        .in_set(StreamingSystems)
                        .in_set(EngineFixedSet::Gameplay),
                );
            }
        }
    }
}

#[derive(Asset, TypePath)]
struct LevelText(Arc<str>);

#[derive(Default, TypePath)]
struct LevelLoader;

impl AssetLoader for LevelLoader {
    type Asset = LevelText;
    type Settings = ();
    type Error = io::Error;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        _: &mut LoadContext<'_>,
    ) -> io::Result<LevelText> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        Ok(LevelText(
            String::from_utf8(bytes).map_err(io::Error::other)?.into(),
        ))
    }
    fn extensions(&self) -> &[&str] {
        &["level.ron"]
    }
}

fn bind_sources(
    server: Res<AssetServer>,
    mut sources: Query<&mut StreamingSource, (Changed<StreamingSource>, Without<SublevelMember>)>,
) {
    for mut source in &mut sources {
        let handle = source
            .partition
            .map(|id| server.load(format!("uuid://{id}.partition.ron")));
        source.bypass_change_detection().handle = handle;
    }
}

enum CellState {
    Pending(Handle<LevelText>),
    Resident(Vec<Entity>),
    Failed,
}

#[derive(Resource, Default)]
struct StreamState {
    wanted: BTreeMap<AssetUuid, DVec3>,
    cells: BTreeMap<AssetUuid, CellState>,
}

fn select_levels(world: &mut World) {
    let mode = world
        .get_resource::<WorldMode>()
        .copied()
        .unwrap_or_default();
    let origin = world
        .get_resource::<WorldOrigin>()
        .copied()
        .unwrap_or_default();

    let sources: Vec<(Entity, Option<Handle<Partition>>)> = {
        let mut query =
            world.query_filtered::<(Entity, &StreamingSource), Without<SublevelMember>>();
        query
            .iter(world)
            .map(|(entity, source)| (entity, source.handle.clone()))
            .collect()
    };

    let mut wanted = BTreeMap::new();
    for (entity, handle) in sources {
        let Some(handle) = handle else {
            continue;
        };
        let Some(local_pos) = origin::entity_local_position(world, entity, mode) else {
            continue;
        };
        let world_pos = origin.to_world(local_pos);
        if let Some(grid) = world.resource::<Assets<Partition>>().get(&handle) {
            grid.collect(world_pos, mode, &mut wanted);
        }
    }
    world.resource_mut::<StreamState>().wanted = wanted;
}

fn reconcile(world: &mut World) {
    let origin_offset = world
        .get_resource::<WorldOrigin>()
        .map_or(DVec3::ZERO, |origin| origin.offset);

    world.resource_scope(|world, mut state: Mut<StreamState>| {
        let StreamState { wanted, cells } = &mut *state;
        cells.retain(|id, cell| {
            if wanted.contains_key(id) {
                return true;
            }
            if let CellState::Resident(entities) = cell {
                for &entity in entities.iter() {
                    if world.get_entity(entity).is_ok() {
                        world.despawn(entity);
                    }
                }
            }
            false
        });
        // Bound both outstanding reads and reflected instantiations on the game thread.
        let pending = cells
            .values()
            .filter(|c| matches!(c, CellState::Pending(_)))
            .count();
        let mut requests = 4_usize.saturating_sub(pending);
        let mut spawns = 2;
        for (&id, &cell_origin) in wanted.iter() {
            let cell = match cells.entry(id) {
                std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::btree_map::Entry::Vacant(e) if requests > 0 => {
                    requests -= 1;
                    e.insert(CellState::Pending(
                        world
                            .resource::<AssetServer>()
                            .load(format!("uuid://{id}.level.ron")),
                    ))
                }
                _ => continue,
            };
            let CellState::Pending(handle) = cell else {
                continue;
            };
            if spawns == 0 {
                continue;
            }
            let Some(level) = world
                .resource::<Assets<LevelText>>()
                .get(&*handle)
                .map(|t| t.0.clone())
            else {
                if matches!(
                    world.resource::<AssetServer>().load_state(handle.id()),
                    bevy_asset::LoadState::Failed(_)
                ) {
                    *cell = CellState::Failed;
                }
                continue;
            };
            spawns -= 1;
            *cell = match spawn_sublevel(world, &level) {
                Ok(entities) => {
                    let net_offset = cell_origin - origin_offset;
                    if net_offset != DVec3::ZERO {
                        for &entity in &entities {
                            if world.get::<Transform>(entity).is_some()
                                && !origin::is_origin_pinned(world, entity)
                                && !origin::has_transform_ancestor(world, entity)
                                && let Some(mut transform) = world.get_mut::<Transform>(entity)
                            {
                                transform.translation =
                                    (transform.translation.as_dvec3() + net_offset).as_vec3();
                            }
                        }
                    }
                    // Immediately synchronize GlobalTransform for the entire spawned sublevel
                    // hierarchy so gameplay/physics/VFX systems running before PostUpdate see
                    // exact world-offset coordinates.
                    for &entity in &entities {
                        if let Some(global) = origin::compute_global_transform(world, entity)
                            && let Some(mut gt) = world.get_mut::<GlobalTransform>(entity)
                        {
                            *gt = global;
                        }
                    }
                    CellState::Resident(entities)
                }
                Err(error) => {
                    tracing::error!(%id, %error, "loading sublevel");
                    CellState::Failed
                }
            };
        }
    });
}
