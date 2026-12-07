//! Floating-origin recentering for large 2D and 3D worlds.
//!
//! Keeps the active [`FloatingOrigin`] entity near local `(0, 0, 0)` so `f32` rendering,
//! physics, and audio retain full precision arbitrarily far from the authored world origin,
//! while tracking the exact accumulated displacement in `f64` inside [`WorldOrigin`].

use std::collections::HashSet;

use bevy_ecs::prelude::*;
use bevy_math::{DVec3, Vec3, Vec3A};
use bevy_reflect::{std_traits::ReflectDefault, Reflect};
use bevy_transform::components::{GlobalTransform, Transform};
use engine_core::{EntityGuid, WorldMode};
use engine_physics::{PhysicsOptions, PhysicsWorld2D, PhysicsWorld3D};
use engine_scene::serialization::{collect_subtree_entities, SublevelMember};
use engine_vfx::VfxOriginShift;

/// High-precision world-space coordinate corresponding to local simulation `(0, 0, 0)`.
///
/// For any entity at local simulation position `p: Vec3`, its true world-space position
/// is `origin.to_world(p) == origin.offset + p.as_dvec3()`. Reset to zero whenever the
/// scene is cleared or PIE stops.
#[derive(Resource, Reflect, Debug, Default, Clone, Copy, PartialEq)]
#[reflect(Resource, Default)]
pub struct WorldOrigin {
    /// Accumulated world-space coordinates of the current local simulation origin.
    pub offset: DVec3,
    /// Number of recenter shifts executed since the scene started.
    pub shift_count: u64,
    /// Displacement applied by the most recent shift (`Vec3::ZERO` before any shift).
    pub last_shift: Vec3,
}

impl WorldOrigin {
    /// Converts a local simulation-space coordinate into high-precision world space.
    #[must_use]
    pub fn to_world(&self, local: Vec3) -> DVec3 {
        self.offset + local.as_dvec3()
    }

    /// Converts a high-precision world-space coordinate into local simulation space.
    #[must_use]
    pub fn to_local(&self, world: DVec3) -> Vec3 {
        (world - self.offset).as_vec3()
    }

    pub(crate) fn record_shift(&mut self, delta: Vec3) {
        self.offset += delta.as_dvec3();
        self.shift_count = self.shift_count.saturating_add(1);
        self.last_shift = delta;
    }
}

/// Authored focus entity whose distance from local `(0, 0, 0)` triggers floating-origin shifts.
///
/// Whenever any active axis of this entity exceeds `threshold`, all non-pinned root transforms,
/// Rapier 2D/3D physics spaces, and world-space GPU particle buffers shift toward `(0, 0, 0)`
/// and [`WorldOrigin`] accumulates the exact displacement in `f64`.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
#[reflect(Component, Default)]
#[require(Transform, FloatingOriginState)]
pub struct FloatingOrigin {
    /// Maximum distance along any active axis before recentering (must be finite and positive).
    pub threshold: f32,
}

impl Default for FloatingOrigin {
    fn default() -> Self {
        Self { threshold: 512.0 }
    }
}

/// Transient runtime telemetry updated on persistent [`FloatingOrigin`] entities during gameplay.
///
/// Excluded from scene serialization and PIE snapshots.
#[derive(Component, Reflect, Debug, Default, Clone, Copy, PartialEq)]
#[reflect(Component)]
pub struct FloatingOriginState {
    /// `true` on the active entity currently driving floating-origin recentering.
    pub active: bool,
    /// Accumulated world-space origin offset `(x, y, z)`.
    pub origin_offset: DVec3,
    /// High-precision world-space position of this entity (`origin_offset + local_position`).
    pub world_position: DVec3,
    /// Total recenter shifts performed in this session.
    pub shift_count: u64,
}

/// Marks a root entity (and its entire descendant subtree) as anchored to the local simulation
/// origin so floating-origin recentering leaves it untouched (for skyboxes or origin-locked rigs).
#[derive(Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Eq)]
#[reflect(Component, Default)]
pub struct OriginPinned;

/// Observer event fired immediately after [`WorldOrigin`] recenters the simulation space.
///
/// Every non-pinned root entity's local translation was adjusted by `-delta`.
#[derive(Event, Debug, Clone, Copy, PartialEq)]
pub struct OriginShifted {
    /// Positive displacement added to [`WorldOrigin::offset`] (`-delta` was added to local transforms).
    pub delta: Vec3,
    /// New accumulated [`WorldOrigin::offset`] after this shift.
    pub origin_offset: DVec3,
    /// Monotonic count of recenter shifts executed in this session.
    pub shift_count: u64,
}

/// Computes the per-axis recenter shift vector for `pos` under `threshold` and `mode`.
///
/// - Returns `Vec3::ZERO` if `pos` or `threshold` is non-finite, or `threshold <= 0.0`.
/// - Only shifts axes whose magnitude is at least `threshold`, avoiding vertical shifts
///   during flat traversal and guaranteeing hysteresis against boundary oscillation.
/// - Rounds to exact integers when `threshold >= 1.0` so [`WorldOrigin::offset`] remains
///   bit-exact in `f64` across millions of shifts and 2D pixel grids stay aligned.
/// - Never shifts Z in [`WorldMode::Mode2D`] so sprite draw-order depth is preserved.
#[must_use]
pub fn compute_shift_delta(pos: Vec3, threshold: f32, mode: WorldMode) -> Vec3 {
    if !pos.is_finite() || !threshold.is_finite() || threshold <= 0.0 {
        return Vec3::ZERO;
    }
    let axis = |coord: f32| {
        if coord.abs() < threshold {
            0.0
        } else if threshold >= 1.0 {
            coord.round()
        } else {
            coord
        }
    };
    Vec3::new(
        axis(pos.x),
        axis(pos.y),
        if mode == WorldMode::Mode2D {
            0.0
        } else {
            axis(pos.z)
        },
    )
}

/// Computes `entity`'s current local-simulation-space [`GlobalTransform`] by walking live
/// `Transform` components up the `ChildOf` hierarchy (cycle-guarded).
///
/// Stops cleanly if an ancestor lacks a `Transform` component (such as a logical folder root).
pub(crate) fn compute_global_transform(world: &World, entity: Entity) -> Option<GlobalTransform> {
    let mut chain = Vec::new();
    let mut current = entity;
    for _ in 0..256 {
        let Some(&transform) = world.get::<Transform>(current) else {
            break;
        };
        chain.push(transform);
        match world.get::<ChildOf>(current).map(ChildOf::parent) {
            Some(parent) if parent != current => current = parent,
            _ => break,
        }
    }
    let mut global = GlobalTransform::from(*chain.last()?);
    for transform in chain.iter().rev().skip(1) {
        global = global.mul_transform(*transform);
    }
    Some(global)
}

pub(crate) fn has_transform_ancestor(world: &World, mut entity: Entity) -> bool {
    for _ in 0..256 {
        let Some(parent) = world.get::<ChildOf>(entity).map(ChildOf::parent) else {
            return false;
        };
        if parent == entity {
            return false;
        }
        if world.get::<Transform>(parent).is_some() {
            return true;
        }
        entity = parent;
    }
    false
}

fn nearest_transform_ancestor(world: &World, mut entity: Entity) -> Option<Entity> {
    for _ in 0..256 {
        let parent = world.get::<ChildOf>(entity).map(ChildOf::parent)?;
        if parent == entity {
            return None;
        }
        if world.get::<Transform>(parent).is_some() {
            return Some(parent);
        }
        entity = parent;
    }
    None
}

pub(crate) fn is_origin_pinned(world: &World, mut entity: Entity) -> bool {
    for _ in 0..256 {
        if world.get::<OriginPinned>(entity).is_some() {
            return true;
        }
        let Some(parent) = world.get::<ChildOf>(entity).map(ChildOf::parent) else {
            return false;
        };
        if parent == entity {
            return false;
        }
        entity = parent;
    }
    false
}

pub(crate) fn entity_local_position(world: &World, entity: Entity, mode: WorldMode) -> Option<Vec3> {
    let mut chain = Vec::new();
    let mut current = entity;
    for _ in 0..256 {
        let Some(&transform) = world.get::<Transform>(current) else {
            break;
        };
        chain.push((current, transform));
        match world.get::<ChildOf>(current).map(ChildOf::parent) {
            Some(parent) if parent != current => current = parent,
            _ => break,
        }
    }
    if chain.is_empty() {
        return None;
    }

    let simulating = world
        .get_resource::<PhysicsOptions>()
        .is_some_and(|opts| opts.simulate);
    let physics_3d = simulating
        .then(|| world.get_resource::<PhysicsWorld3D>())
        .flatten();
    let physics_2d = simulating
        .then(|| world.get_resource::<PhysicsWorld2D>())
        .flatten();

    let mut global = GlobalTransform::IDENTITY;
    for &(node, local) in chain.iter().rev() {
        global = global.mul_transform(local);
        if !simulating {
            continue;
        }
        let live_3d = |global: GlobalTransform| {
            let p3 = physics_3d?;
            p3.body_translation(node)?;
            p3.authoritative_world_transform(node, &local, global.compute_transform())
        };
        let live_2d = |global: GlobalTransform| {
            let p2 = physics_2d?;
            p2.body_translation(node)?;
            p2.authoritative_world_transform(node, &local, global.compute_transform())
        };
        let authoritative = if mode != WorldMode::Mode2D {
            live_3d(global).or_else(|| live_2d(global))
        } else {
            live_2d(global).or_else(|| live_3d(global))
        };
        if let Some(updated) = authoritative {
            global = GlobalTransform::from(updated);
        }
    }
    Some(global.translation())
}

fn collect_pinned_set(world: &mut World) -> (Vec<Entity>, HashSet<Entity>) {
    let pinned_markers: Vec<Entity> = {
        let mut query = world.query_filtered::<Entity, With<OriginPinned>>();
        query.iter(world).collect()
    };
    let pinned_set = if pinned_markers.is_empty() {
        HashSet::new()
    } else {
        let mut set = HashSet::new();
        for marker in &pinned_markers {
            for entity in collect_subtree_entities(world, *marker) {
                set.insert(entity);
            }
        }
        set
    };
    (pinned_markers, pinned_set)
}

/// Evaluates the primary persistent [`FloatingOrigin`] entity and shifts all non-pinned
/// world state back near `(0, 0, 0)` whenever an active axis exceeds its threshold.
pub(crate) fn recenter_origin(world: &mut World) {
    let mode = world
        .get_resource::<WorldMode>()
        .copied()
        .unwrap_or_default();

    // Clear stale `active` flags if a FloatingOrigin component was removed mid-PIE.
    {
        let mut orphaned =
            world.query_filtered::<&mut FloatingOriginState, Without<FloatingOrigin>>();
        for mut state in orphaned.iter_mut(world) {
            if state.active {
                state.active = false;
            }
        }
    }

    let mut candidates: Vec<(Option<EntityGuid>, Entity, f32)> = {
        let mut query = world
            .query_filtered::<(Entity, &FloatingOrigin, Option<&EntityGuid>), Without<SublevelMember>>();
        query
            .iter(world)
            .map(|(entity, origin, guid)| (guid.copied(), entity, origin.threshold))
            .collect()
    };
    if candidates.is_empty() {
        return;
    }
    // Sort deterministically so multiple FloatingOrigin entities never flap between runs.
    candidates.sort_unstable_by_key(|&(guid, entity, _)| (guid, entity));

    let primary = candidates.iter().copied().find(|&(_, entity, threshold)| {
        threshold.is_finite() && threshold > 0.0 && !is_origin_pinned(world, entity)
    });

    let mut shifted = false;
    if let Some((_, primary_entity, threshold)) = primary
        && let Some(local_pos) = entity_local_position(world, primary_entity, mode)
    {
        let delta = compute_shift_delta(local_pos, threshold, mode);
        if delta != Vec3::ZERO {
            apply_world_shift(world, delta);
            shifted = true;
        }
    }

    if !shifted
        && world
            .get_resource::<VfxOriginShift>()
            .is_some_and(|s| s.world_offset != DVec3::ZERO || !s.pinned_entities.is_empty())
    {
        let (_, pinned_set) = collect_pinned_set(world);
        if let Some(mut vfx_shift) = world.get_resource_mut::<VfxOriginShift>() {
            vfx_shift.set_pinned_entities(pinned_set);
        }
    }

    let origin_snapshot = world
        .get_resource::<WorldOrigin>()
        .copied()
        .unwrap_or_default();
    let primary_entity = primary.map(|(_, entity, _)| entity);
    for &(_, entity, _) in &candidates {
        let local_pos = entity_local_position(world, entity, mode).unwrap_or(Vec3::ZERO);
        let world_position = origin_snapshot.to_world(local_pos);
        let active = primary_entity == Some(entity);
        if let Some(mut state) = world.get_mut::<FloatingOriginState>(entity) {
            state.active = active;
            state.origin_offset = origin_snapshot.offset;
            state.world_position = world_position;
            state.shift_count = origin_snapshot.shift_count;
        }
    }
}

fn apply_world_shift(world: &mut World, delta: Vec3) {
    let shift = -delta;
    let (pinned_markers, pinned_set) = collect_pinned_set(world);

    // Pinned children whose transform-bearing parent is NOT pinned need an inverse local
    // translation compensation so they remain anchored in local simulation space after
    // TransformSystems::Propagate recomputes GlobalTransform from the shifted parent.
    let mut pinned_boundary_children: Vec<(Entity, Vec3)> = Vec::new();
    for &marker in &pinned_markers {
        if world.get::<Transform>(marker).is_none() {
            continue;
        }
        let Some(parent) = world.get::<ChildOf>(marker).map(ChildOf::parent) else {
            continue;
        };
        if pinned_set.contains(&parent) {
            continue;
        }
        let Some(tx_ancestor) = nearest_transform_ancestor(world, marker) else {
            continue;
        };
        if pinned_set.contains(&tx_ancestor) {
            continue;
        }
        if let Some(anc_global) = compute_global_transform(world, tx_ancestor) {
            let mat3 = anc_global.affine().matrix3;
            if mat3.determinant().abs() > 1e-10 {
                let local_delta = Vec3::from(mat3.inverse() * Vec3A::from(delta));
                if local_delta.is_finite() {
                    pinned_boundary_children.push((marker, local_delta));
                }
            }
        }
    }

    // Collect any non-pinned Transform-bearing children whose ancestors lack Transform
    // (logical folder roots without Transform).
    let folder_child_roots: Vec<Entity> = {
        let mut query =
            world.query_filtered::<(Entity, &ChildOf), (With<Transform>, Without<OriginPinned>)>();
        query
            .iter(world)
            .filter_map(|(entity, child_of)| {
                if world.get::<Transform>(child_of.parent()).is_some()
                    || (!pinned_set.is_empty() && pinned_set.contains(&entity))
                    || has_transform_ancestor(world, entity)
                {
                    None
                } else {
                    Some(entity)
                }
            })
            .collect()
    };

    {
        let mut roots =
            world.query_filtered::<&mut Transform, (Without<ChildOf>, Without<OriginPinned>)>();
        for mut transform in roots.iter_mut(world) {
            transform.translation += shift;
        }
    }
    for entity in folder_child_roots {
        if let Some(mut transform) = world.get_mut::<Transform>(entity) {
            transform.translation += shift;
        }
    }
    for &(child, local_delta) in &pinned_boundary_children {
        if let Some(mut transform) = world.get_mut::<Transform>(child) {
            transform.translation += local_delta;
        }
    }

    let affine_shift = Vec3A::from(shift);
    {
        let mut globals = world.query::<(Entity, &mut GlobalTransform)>();
        for (entity, mut global) in globals.iter_mut(world) {
            if !pinned_set.is_empty() && pinned_set.contains(&entity) {
                continue;
            }
            let mut affine = global.affine();
            affine.translation += affine_shift;
            *global = GlobalTransform::from(affine);
        }
    }

    if let Some(mut physics_3d) = world.get_resource_mut::<PhysicsWorld3D>() {
        if pinned_set.is_empty() {
            physics_3d.shift_origin(shift);
        } else {
            physics_3d.shift_origin_filtered(shift, |entity| !pinned_set.contains(&entity));
        }
        for &(child, local_delta) in &pinned_boundary_children {
            physics_3d.sync_pinned_child_shift(child, local_delta, shift);
        }
    }
    if let Some(mut physics_2d) = world.get_resource_mut::<PhysicsWorld2D>() {
        let shift_2d = shift.truncate();
        if pinned_set.is_empty() {
            physics_2d.shift_origin_with_transform_shift(shift_2d, shift, |_| true);
        } else {
            physics_2d.shift_origin_with_transform_shift(shift_2d, shift, |entity| {
                !pinned_set.contains(&entity)
            });
        }
        for &(child, local_delta) in &pinned_boundary_children {
            physics_2d.sync_pinned_child_shift(child, local_delta, shift);
        }
    }

    let (origin_offset, shift_count) = {
        let mut origin = world.get_resource_or_init::<WorldOrigin>();
        origin.record_shift(delta);
        (origin.offset, origin.shift_count)
    };

    if let Some(mut vfx_shift) = world.get_resource_mut::<VfxOriginShift>() {
        vfx_shift.record_shift(delta, origin_offset);
        vfx_shift.set_pinned_entities(pinned_set);
    }

    world.trigger(OriginShifted {
        delta,
        origin_offset,
        shift_count,
    });
}
