//! Viewport 2D/3D picking, light/camera helper icons, and selection outline rendering.

use std::collections::HashSet;

use bevy_camera::{
    visibility::{InheritedVisibility, Visibility},
    Camera, Projection,
};
use bevy_color::Color;
use bevy_ecs::{
    entity::Entity,
    hierarchy::ChildOf,
    message::MessageWriter,
    query::{Has, Or, With},
    resource::Resource,
    system::{Query, Res, ResMut},
};
use bevy_gizmos::gizmos::Gizmos;
use bevy_input::{keyboard::KeyCode, ButtonInput};
use bevy_math::{Isometry2d, Isometry3d, Quat, Vec2, Vec3, Vec3Swizzles};
use bevy_picking::{
    backend::{ray::RayMap, HitData, PointerHits},
    hover::HoverMap,
    pointer::PointerId,
    Pickable,
};
use bevy_transform::components::{GlobalTransform, Transform};
use engine_core::{EntityGuid, EntityGuidMap};
use engine_physics::{Collider2D, Collider3D};
use engine_protocol::{ViewportCameraMode, ViewportMode};
use engine_render::{
    camera::{EditorCamera2d, EditorCamera3d, EditorCameraState},
    gizmo::{GizmoTargetSnapshot, TransformGizmoState},
    picking::{
        EditorOverlayGizmoGroup, EditorPointerState, ViewportFrameInput, OFFSCREEN_POINTER_ID,
    },
    ViewportConfig,
};
use engine_scene::{
    ActiveScene, MeshPrimitive2d, MeshPrimitive3d, SceneCamera2d, SceneCamera3d,
    SceneDirectionalLight, SceneEntity, SceneGltfModel, ScenePointLight, SceneTilemap, SpriteDesc,
};

use crate::selection::{BridgeDirtyFlags, EditorSelection};

/// Currently hovered [`SceneEntity`] GUID under the active viewport cursor.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditorHoveredEntity {
    /// Persistent GUID of the hovered scene entity, if any.
    pub guid: Option<EntityGuid>,
}

/// Walks ancestor links from a hit entity up to the owning [`SceneEntity`] + [`EntityGuid`].
#[must_use]
pub fn resolve_scene_entity(
    start: Entity,
    scene_entities: &Query<&EntityGuid, With<SceneEntity>>,
    parents: &Query<&ChildOf>,
) -> Option<(Entity, EntityGuid)> {
    let mut current = start;
    for _ in 0..16 {
        if let Ok(&guid) = scene_entities.get(current) {
            return Some((current, guid));
        }
        current = parents.get(current).ok()?.parent();
    }
    None
}

fn is_entity_hierarchy_visible(
    start: Entity,
    visibility: Option<&Visibility>,
    inherited: Option<&InheritedVisibility>,
    vis_query: &Query<(&Visibility, Option<&ChildOf>)>,
) -> bool {
    if visibility.is_some_and(|v| *v == Visibility::Hidden) {
        return false;
    }
    if let Ok((vis, mut parent_opt)) = vis_query.get(start) {
        if *vis == Visibility::Hidden {
            return false;
        }
        let mut hops = 0usize;
        while let Some(child_of) = parent_opt {
            if hops >= 16 {
                break;
            }
            hops += 1;
            let parent = child_of.parent();
            let Ok((p_vis, next_parent)) = vis_query.get(parent) else {
                break;
            };
            if *p_vis == Visibility::Hidden {
                return false;
            }
            parent_opt = next_parent;
        }
    }
    // Only trust `InheritedVisibility` if `Visibility::Inherited` isn't contradicted by an un-propagated test frame.
    let _ = inherited;
    true
}

type HelperEntityItem<'a> = (
    Entity,
    &'a GlobalTransform,
    Option<&'a Visibility>,
    Option<&'a InheritedVisibility>,
    Option<&'a Pickable>,
    (
        Has<SceneDirectionalLight>,
        Has<ScenePointLight>,
        Has<SceneCamera3d>,
        Has<SceneCamera2d>,
    ),
    (
        Has<MeshPrimitive3d>,
        Has<MeshPrimitive2d>,
        Has<SpriteDesc>,
        Has<SceneGltfModel>,
        Has<SceneTilemap>,
    ),
    Option<&'a Collider3D>,
    Option<&'a Collider2D>,
);

/// Picking backend for non-mesh editor helper icons (`DirectionalLight`, `PointLight`, `Camera3d`, `Camera2d`)
/// and collider-only entities without visual geometry.
pub(crate) fn helper_icon_picking_backend(
    ray_map: Res<RayMap>,
    cameras: Query<(&Camera, &Projection, &GlobalTransform)>,
    helpers: Query<HelperEntityItem<'_>, With<SceneEntity>>,
    vis_query: Query<(&Visibility, Option<&ChildOf>)>,
    mut pointer_hits: MessageWriter<PointerHits>,
) {
    for (&ray_id, &ray) in ray_map.iter() {
        let Ok((camera, projection, cam_tfm)) = cameras.get(ray_id.camera) else {
            continue;
        };
        if !camera.is_active {
            continue;
        }

        let cam_pos = cam_tfm.translation();
        let mut picks: Vec<(Entity, HitData)> = Vec::new();

        for (
            entity,
            global_tfm,
            vis,
            inherited,
            pickable,
            (has_dir_light, has_point_light, has_cam3d, has_cam2d),
            (has_mesh3d, has_mesh2d, has_sprite, has_gltf, has_tilemap),
            collider3d,
            collider2d,
        ) in &helpers
        {
            let is_light_or_camera = has_dir_light || has_point_light || has_cam3d || has_cam2d;
            let has_visual = has_mesh3d || has_mesh2d || has_sprite || has_gltf || has_tilemap;
            if !is_light_or_camera && (has_visual || (collider3d.is_none() && collider2d.is_none()))
            {
                continue;
            }
            if pickable.is_some_and(|p| !p.is_hoverable) {
                continue;
            }
            if !is_entity_hierarchy_visible(entity, vis, inherited, &vis_query) {
                continue;
            }

            let center = global_tfm.translation();
            match projection {
                Projection::Perspective(_) => {
                    if is_light_or_camera {
                        let dist = center.distance(cam_pos).max(0.5);
                        let radius = (dist * 0.045).clamp(0.18, 1.5);
                        if let Some(t) =
                            ray_sphere_intersect(ray.origin, *ray.direction, center, radius)
                        {
                            let hit_pos = ray.origin + *ray.direction * t;
                            picks.push((
                                entity,
                                HitData::new(
                                    ray_id.camera,
                                    t,
                                    Some(hit_pos),
                                    Some(-*ray.direction),
                                ),
                            ));
                        }
                    } else if let Some(col3d) = collider3d {
                        let hit_t = match col3d {
                            Collider3D::Ball(r) => {
                                let scale = global_tfm.to_scale_rotation_translation().0.abs();
                                let world_r = r.abs().max(0.02) * scale.max_element();
                                ray_sphere_intersect(ray.origin, *ray.direction, center, world_r)
                            }
                            _ => {
                                let local_from_world = global_tfm.affine().inverse();
                                let local_origin = local_from_world.transform_point3(ray.origin);
                                let local_dir = local_from_world.transform_vector3(*ray.direction);
                                let half = collider3d_local_half_extents(col3d);
                                ray_local_aabb_intersect(local_origin, local_dir, half)
                            }
                        };
                        if let Some(t) = hit_t {
                            let hit_pos = ray.origin + *ray.direction * t;
                            picks.push((
                                entity,
                                HitData::new(
                                    ray_id.camera,
                                    t,
                                    Some(hit_pos),
                                    Some(-*ray.direction),
                                ),
                            ));
                        }
                    }
                }
                Projection::Orthographic(ortho) => {
                    let dir_z = ray.direction.z;
                    if dir_z.abs() <= 1e-5 {
                        continue;
                    }
                    let t = (center.z - ray.origin.z) / dir_z;
                    if t < 0.0 {
                        continue;
                    }
                    let hit_pos = ray.origin + *ray.direction * t;
                    if is_light_or_camera {
                        if !has_cam2d && !has_dir_light && !has_point_light {
                            continue;
                        }
                        let half = (20.0 * ortho.scale).clamp(6.0, 200.0);
                        if (hit_pos.x - center.x).abs() <= half
                            && (hit_pos.y - center.y).abs() <= half
                        {
                            picks.push((
                                entity,
                                HitData::new(ray_id.camera, t, Some(hit_pos), Some(Vec3::Z)),
                            ));
                        }
                    } else if let Some(col2d) = collider2d {
                        let is_hit = match col2d {
                            Collider2D::Ball(r) => {
                                let scale_2d = global_tfm
                                    .to_scale_rotation_translation()
                                    .0
                                    .xy()
                                    .abs()
                                    .max_element();
                                (hit_pos.xy() - center.xy()).length() <= r.abs().max(2.0) * scale_2d
                            }
                            _ => {
                                let local_hit =
                                    global_tfm.affine().inverse().transform_point3(hit_pos);
                                let half = collider2d_local_half_extents(col2d);
                                local_hit.x.abs() <= half.x && local_hit.y.abs() <= half.y
                            }
                        };
                        if is_hit {
                            picks.push((
                                entity,
                                HitData::new(ray_id.camera, t, Some(hit_pos), Some(Vec3::Z)),
                            ));
                        }
                    }
                }
                Projection::Custom(_) => {}
            }
        }

        if !picks.is_empty() {
            pointer_hits.write(PointerHits::new(
                ray_id.pointer,
                picks,
                camera.order as f32 + 0.05,
            ));
        }
    }
}

type EditorCameraLookupFilter = Or<(With<EditorCamera3d>, With<EditorCamera2d>)>;

fn collect_topmost_selected_targets(
    selection: &EditorSelection,
    guid_map: Option<&EntityGuidMap>,
    transforms: &Query<(&Transform, &GlobalTransform, Option<&ChildOf>)>,
    scene_entities: &Query<&EntityGuid, With<SceneEntity>>,
) -> Vec<GizmoTargetSnapshot> {
    let Some(map) = guid_map else {
        return Vec::new();
    };
    let selected_set: HashSet<EntityGuid> = selection.guids().iter().copied().collect();
    let mut targets = Vec::new();

    for &guid in selection.guids() {
        let Some(entity) = map.get_entity(guid) else {
            continue;
        };
        let Ok((local_tfm, global_tfm, mut parent_opt)) = transforms.get(entity) else {
            continue;
        };

        // Skip children when an ancestor is already selected so parent + child transforms don't double-apply.
        let mut ancestor_selected = false;
        let mut parent_global = None;
        if let Some(direct_parent) = parent_opt
            && let Ok((_, p_global, _)) = transforms.get(direct_parent.parent())
        {
            parent_global = Some(*p_global);
        }
        let mut hops = 0usize;
        while let Some(child_of) = parent_opt {
            if hops >= 32 {
                break;
            }
            hops += 1;
            let parent_entity = child_of.parent();
            if let Ok(&p_guid) = scene_entities.get(parent_entity)
                && selected_set.contains(&p_guid)
            {
                ancestor_selected = true;
                break;
            }
            parent_opt = transforms
                .get(parent_entity)
                .ok()
                .and_then(|(_, _, next)| next);
        }

        if ancestor_selected {
            continue;
        }

        targets.push(GizmoTargetSnapshot {
            guid,
            entity,
            local_transform: *local_tfm,
            global_transform: *global_tfm,
            parent_global,
        });
    }

    targets
}

/// Processes gizmo `W`/`E`/`R` shortcuts and interactive 3D/2D transform handle drags.
#[expect(
    clippy::too_many_arguments,
    reason = "Coordinates shortcuts, active camera projection, pointer ray, and hierarchy targets"
)]
pub(crate) fn update_transform_gizmos_system(
    config: Res<ViewportConfig>,
    camera_state: Res<EditorCameraState>,
    frame_input: Res<ViewportFrameInput>,
    pointer_state: Res<EditorPointerState>,
    selection: Res<EditorSelection>,
    guid_map: Option<Res<EntityGuidMap>>,
    mut gizmo_state: ResMut<TransformGizmoState>,
    mut active_scene: Option<ResMut<ActiveScene>>,
    native_keys: Option<Res<ButtonInput<KeyCode>>>,
    brush_tool: Option<Res<engine_terrain::TerrainBrushTool>>,
    cameras: Query<(&Camera, &Projection, &GlobalTransform), EditorCameraLookupFilter>,
    mut transforms: Query<(&mut Transform, &GlobalTransform, Option<&ChildOf>)>,
    scene_entities: Query<&EntityGuid, With<SceneEntity>>,
) {
    if brush_tool.as_deref().is_some_and(engine_terrain::TerrainBrushTool::is_active) {
        return;
    }
    let rmb_held = pointer_state.right_down || camera_state.is_right_down();
    gizmo_state.apply_shortcuts(
        &frame_input.events,
        native_keys.as_deref(),
        rmb_held,
        config.mode == ViewportMode::NativeWindow,
    );

    let targets = {
        let ro_transforms = transforms.as_readonly();
        collect_topmost_selected_targets(
            &selection,
            guid_map.as_deref(),
            &ro_transforms,
            &scene_entities,
        )
    };

    let active_cam = pointer_state
        .active_camera
        .and_then(|cam_e| cameras.get(cam_e).ok())
        .or_else(|| cameras.iter().find(|(cam, _, _)| cam.is_active));

    let updates =
        gizmo_state.update_interaction(config.camera_mode, active_cam, &pointer_state, &targets);

    if !updates.is_empty() {
        for (entity, next_tfm) in updates {
            if let Ok((mut tfm, _, _)) = transforms.get_mut(entity) {
                *tfm = next_tfm;
            }
        }
        if let Some(scene) = active_scene.as_deref_mut() {
            scene.dirty = true;
        }
    } else if !gizmo_state.inspector_refresh_guids.is_empty()
        && let Some(scene) = active_scene.as_deref_mut()
    {
        scene.dirty = true;
    }
}

/// Resolves hovered scene entities from `HoverMap` and updates [`EditorSelection`] on clean clicks.
#[expect(
    clippy::too_many_arguments,
    reason = "Synchronizes HoverMap, gizmo click guard, pointer clicks, EntityGuidMap pruning, and IPC flags"
)]
pub(crate) fn handle_viewport_selection_picking(
    guid_map: Option<Res<EntityGuidMap>>,
    pointer_state: Res<EditorPointerState>,
    gizmo_state: Option<Res<TransformGizmoState>>,
    brush_tool: Option<Res<engine_terrain::TerrainBrushTool>>,
    hover_map: Option<Res<HoverMap>>,
    mut selection: ResMut<EditorSelection>,
    mut hovered: ResMut<EditorHoveredEntity>,
    mut dirty: ResMut<BridgeDirtyFlags>,
    scene_entities: Query<&EntityGuid, With<SceneEntity>>,
    parents: Query<&ChildOf>,
) {
    if brush_tool.as_deref().is_some_and(engine_terrain::TerrainBrushTool::is_active) {
        hovered.guid = None;
        return;
    }
    if let Some(map) = guid_map.as_deref() {
        let valid: Vec<EntityGuid> = selection
            .guids()
            .iter()
            .copied()
            .filter(|guid| map.contains_guid(*guid))
            .collect();
        if valid.len() != selection.guids().len() && selection.set(valid) {
            dirty.selection_dirty = true;
        }
    }

    let mut top_hovered: Option<(f32, EntityGuid)> = None;
    if let Some(hover_map_res) = hover_map.as_deref() {
        let candidates = [
            pointer_state.pointer_id,
            Some(OFFSCREEN_POINTER_ID),
            Some(PointerId::Mouse),
        ];
        for pointer_id in candidates.into_iter().flatten() {
            let Some(hits) = hover_map_res.get(&pointer_id) else {
                continue;
            };
            for (&hit_entity, hit_data) in hits {
                if let Some((_, guid)) = resolve_scene_entity(hit_entity, &scene_entities, &parents)
                {
                    let replace =
                        top_hovered.is_none_or(|(best_depth, _)| hit_data.depth < best_depth);
                    if replace {
                        top_hovered = Some((hit_data.depth, guid));
                    }
                }
            }
            if top_hovered.is_some() {
                break;
            }
        }
    }

    let hovered_guid = top_hovered.map(|(_, guid)| guid);
    hovered.guid = hovered_guid;

    if gizmo_state
        .as_deref()
        .is_some_and(|g| g.consumed_pointer_click || g.is_dragging())
    {
        return;
    }

    let clean_left_click = pointer_state.left_just_released
        && !pointer_state.right_down
        && !pointer_state.middle_down
        && !pointer_state.alt_down
        && pointer_state.max_drag_distance <= 5.0;

    if !clean_left_click {
        return;
    }

    let multi_select = pointer_state.ctrl_down || pointer_state.shift_down;
    let changed = match (hovered_guid, multi_select) {
        (Some(guid), true) => {
            let mut next = selection.guids().to_vec();
            if let Some(existing_idx) = next.iter().position(|g| *g == guid) {
                next.remove(existing_idx);
            } else {
                next.push(guid);
            }
            selection.set(next)
        }
        (Some(guid), false) => selection.set(vec![guid]),
        (None, true) => false,
        (None, false) => selection.clear(),
    };

    if changed {
        dirty.selection_dirty = true;
    }
}

type SceneOverlayVisuals<'a> = (
    Option<&'a MeshPrimitive3d>,
    Option<&'a MeshPrimitive2d>,
    Option<&'a SpriteDesc>,
    Option<&'a SceneGltfModel>,
    Option<&'a SceneTilemap>,
);

type SceneOverlayPhysics<'a> = (Option<&'a Collider3D>, Option<&'a Collider2D>);

type SceneOverlayHelpers<'a> = (
    Option<&'a SceneDirectionalLight>,
    Option<&'a ScenePointLight>,
    Option<&'a SceneCamera3d>,
    Option<&'a SceneCamera2d>,
);

type SceneOverlayItem<'a> = (
    Entity,
    &'a EntityGuid,
    &'a GlobalTransform,
    Option<&'a Visibility>,
    SceneOverlayVisuals<'a>,
    SceneOverlayPhysics<'a>,
    SceneOverlayHelpers<'a>,
);

/// Muted semi-transparent amber used for selected entity outlines so they stay legible
/// without overpowering the scene or triggering HDR bloom glare.
pub const SELECTION_OUTLINE_COLOR: Color = Color::srgba(0.78, 0.54, 0.24, 0.52);

/// Subtle semi-transparent blue used for hovered entity outlines.
pub const HOVER_OUTLINE_COLOR: Color = Color::srgba(0.42, 0.66, 0.80, 0.36);

/// Draws 2D/3D helper icons (lights/cameras) and shape-aware selection outlines.
pub(crate) fn draw_editor_helper_icons_and_selection(
    config: Res<ViewportConfig>,
    selection: Res<EditorSelection>,
    hovered: Res<EditorHoveredEntity>,
    mut gizmos: Gizmos<EditorOverlayGizmoGroup>,
    entities: Query<SceneOverlayItem<'_>, With<SceneEntity>>,
    vis_query: Query<(&Visibility, Option<&ChildOf>)>,
    cam3d_query: Query<&GlobalTransform, With<EditorCamera3d>>,
) {
    let selected_color = SELECTION_OUTLINE_COLOR;
    let hover_color = HOVER_OUTLINE_COLOR;
    let cam3d_pos = cam3d_query.iter().next().map(GlobalTransform::translation);
    let selected_guids = selection.guids();
    let selected_set: Option<HashSet<EntityGuid>> = if selected_guids.len() > 4 {
        Some(selected_guids.iter().copied().collect())
    } else {
        None
    };

    for (
        entity,
        guid,
        global_tfm,
        vis,
        (mesh3d, mesh2d, sprite_desc, gltf_model, tilemap),
        (collider3d, collider2d),
        (dir_light, point_light, cam3d, cam2d),
    ) in &entities
    {
        let has_helper = match config.camera_mode {
            ViewportCameraMode::Mode3D => {
                dir_light.is_some() || point_light.is_some() || cam3d.is_some() || cam2d.is_some()
            }
            ViewportCameraMode::Mode2D => {
                cam2d.is_some() || point_light.is_some() || dir_light.is_some()
            }
        };
        let is_selected = if selected_guids.is_empty() {
            false
        } else if let Some(ref set) = selected_set {
            set.contains(guid)
        } else {
            selected_guids.contains(guid)
        };
        let is_hovered = !is_selected && hovered.guid == Some(*guid);
        if !has_helper && !is_selected && !is_hovered {
            continue;
        }
        if !is_entity_hierarchy_visible(entity, vis, None, &vis_query) {
            continue;
        }

        let center = global_tfm.translation();
        let (scale, rot, _) = global_tfm.to_scale_rotation_translation();

        let icon_scale_3d = cam3d_pos
            .map(|c| (center.distance(c) * 0.035).clamp(0.16, 1.2))
            .unwrap_or(0.35);

        match config.camera_mode {
            ViewportCameraMode::Mode3D => {
                if dir_light.is_some() {
                    let color = if is_selected {
                        selected_color
                    } else {
                        Color::srgb(1.0, 0.88, 0.28)
                    };
                    gizmos.circle(Isometry3d::new(center, rot), icon_scale_3d * 0.85, color);
                    let forward = rot * Vec3::NEG_Z;
                    let right = rot * Vec3::X;
                    let up = rot * Vec3::Y;
                    gizmos.arrow(center, center + forward * (icon_scale_3d * 2.2), color);
                    for offset in [
                        right * icon_scale_3d * 0.6,
                        -right * icon_scale_3d * 0.6,
                        up * icon_scale_3d * 0.6,
                        -up * icon_scale_3d * 0.6,
                    ] {
                        gizmos.line(
                            center + offset,
                            center + offset + forward * (icon_scale_3d * 1.4),
                            color,
                        );
                    }
                } else if point_light.is_some() {
                    let color = if is_selected {
                        selected_color
                    } else {
                        Color::srgb(1.0, 0.78, 0.22)
                    };
                    let r = icon_scale_3d * 0.7;
                    gizmos.circle(Isometry3d::new(center, rot), r, color);
                    gizmos.circle(
                        Isometry3d::new(
                            center,
                            rot * Quat::from_rotation_x(core::f32::consts::FRAC_PI_2),
                        ),
                        r,
                        color,
                    );
                    gizmos.circle(
                        Isometry3d::new(
                            center,
                            rot * Quat::from_rotation_y(core::f32::consts::FRAC_PI_2),
                        ),
                        r,
                        color,
                    );
                } else if cam3d.is_some() {
                    let color = if is_selected {
                        selected_color
                    } else {
                        Color::srgb(0.45, 0.82, 1.0)
                    };
                    draw_camera_3d_frustum(&mut gizmos, center, rot, icon_scale_3d, color);
                } else if cam2d.is_some() {
                    let color = if is_selected {
                        selected_color
                    } else {
                        Color::srgb(0.45, 0.82, 1.0)
                    };
                    draw_camera_3d_frustum(&mut gizmos, center, rot, icon_scale_3d * 0.85, color);
                }

                if is_selected || is_hovered {
                    let outline_color = if is_selected {
                        selected_color
                    } else {
                        hover_color
                    };
                    let is_helper = dir_light.is_some()
                        || point_light.is_some()
                        || cam3d.is_some()
                        || cam2d.is_some();
                    draw_selection_outline_3d(
                        &mut gizmos,
                        global_tfm,
                        scale,
                        rot,
                        center,
                        cam3d_pos,
                        mesh3d,
                        mesh2d,
                        sprite_desc,
                        gltf_model,
                        tilemap,
                        collider3d,
                        is_helper.then_some(icon_scale_3d),
                        outline_color,
                    );
                }
            }
            ViewportCameraMode::Mode2D => {
                if let Some(c2d) = cam2d {
                    let color = if is_selected {
                        selected_color
                    } else {
                        Color::srgb(0.45, 0.82, 1.0)
                    };
                    let angle = rot.to_euler(bevy_math::EulerRot::ZYX).0;
                    let frame_size =
                        Vec2::new(config.width as f32, config.height as f32) * c2d.scale.max(0.05);
                    gizmos.rect_2d(
                        Isometry2d::new(center.xy(), bevy_math::Rot2::radians(angle)),
                        frame_size,
                        color,
                    );
                    gizmos.circle_2d(center.xy(), 14.0, color);
                } else if point_light.is_some() || dir_light.is_some() {
                    let color = if is_selected {
                        selected_color
                    } else {
                        Color::srgb(1.0, 0.84, 0.25)
                    };
                    gizmos.circle_2d(center.xy(), 16.0, color);
                    if dir_light.is_some() {
                        let dir = (rot * Vec3::NEG_Z).xy();
                        let len = dir.length();
                        let arrow_dir = if len > 1e-3 { dir / len } else { Vec2::X };
                        gizmos.arrow_2d(center.xy(), center.xy() + arrow_dir * 34.0, color);
                    }
                }

                if is_selected || is_hovered {
                    let outline_color = if is_selected {
                        selected_color
                    } else {
                        hover_color
                    };
                    let is_helper = cam2d.is_some() || dir_light.is_some() || point_light.is_some();
                    draw_selection_outline_2d(
                        &mut gizmos,
                        global_tfm,
                        scale,
                        rot,
                        center,
                        mesh2d,
                        sprite_desc,
                        tilemap,
                        collider2d,
                        is_helper,
                        outline_color,
                    );
                }
            }
        }
    }
}

fn ray_sphere_intersect(origin: Vec3, dir: Vec3, center: Vec3, radius: f32) -> Option<f32> {
    let oc = origin - center;
    let b = oc.dot(dir);
    let c = oc.length_squared() - radius * radius;
    if c <= 0.0 {
        return Some(0.0);
    }
    if b > 0.0 {
        return None;
    }
    let disc = b * b - c;
    if disc < 0.0 {
        return None;
    }
    Some((-b - disc.sqrt()).max(0.0))
}

fn ray_local_aabb_intersect(origin: Vec3, dir: Vec3, half: Vec3) -> Option<f32> {
    let mut tmin = 0.0_f32;
    let mut tmax = f32::INFINITY;
    for axis in 0..3 {
        let o = origin[axis];
        let d = dir[axis];
        let h = half[axis];
        if d.abs() <= 1e-8 {
            if o < -h || o > h {
                return None;
            }
        } else {
            let inv = 1.0 / d;
            let mut t1 = (-h - o) * inv;
            let mut t2 = (h - o) * inv;
            if t1 > t2 {
                core::mem::swap(&mut t1, &mut t2);
            }
            tmin = tmin.max(t1);
            tmax = tmax.min(t2);
            if tmin > tmax {
                return None;
            }
        }
    }
    Some(tmin)
}

fn collider3d_local_half_extents(collider: &Collider3D) -> Vec3 {
    match collider {
        Collider3D::Cuboid(half) => half.abs().max(Vec3::splat(0.02)),
        Collider3D::Ball(r) => Vec3::splat(r.abs().max(0.02)),
        Collider3D::Capsule(half_seg, r) => {
            let r = r.abs().max(0.02);
            Vec3::new(r, half_seg.abs() + r, r)
        }
        Collider3D::Cylinder(half_h, r) => {
            let r = r.abs().max(0.02);
            Vec3::new(r, half_h.abs().max(0.02), r)
        }
        Collider3D::ConvexHull(pts) => pts
            .iter()
            .fold(Vec3::ZERO, |acc, v| acc.max(v.abs()))
            .max(Vec3::splat(0.05)),
        Collider3D::TriMesh { vertices, .. } => vertices
            .iter()
            .fold(Vec3::ZERO, |acc, v| acc.max(v.abs()))
            .max(Vec3::splat(0.05)),
        Collider3D::Heightfield { scale, .. } => (scale.abs() * 0.5).max(Vec3::splat(0.05)),
    }
}

fn collider2d_local_half_extents(collider: &Collider2D) -> Vec2 {
    match collider {
        Collider2D::Cuboid(half) => half.abs().max(Vec2::splat(2.0)),
        Collider2D::Ball(r) => Vec2::splat(r.abs().max(2.0)),
        Collider2D::Capsule(half_seg, r) => {
            let r = r.abs().max(2.0);
            Vec2::new(r, half_seg.abs() + r)
        }
        Collider2D::Segment(a, b) => {
            Vec2::new(a.x.abs().max(b.x.abs()), a.y.abs().max(b.y.abs())).max(Vec2::splat(4.0))
        }
        Collider2D::ConvexPolygon(pts) | Collider2D::Polyline(pts) => pts
            .iter()
            .fold(Vec2::ZERO, |acc, v| acc.max(v.abs()))
            .max(Vec2::splat(4.0)),
        Collider2D::TilemapCollider { tile_scale, .. } => Vec2::splat(48.0 * tile_scale.max(0.1)),
    }
}

fn entity_local_half_extents_3d(
    mesh3d: Option<&MeshPrimitive3d>,
    mesh2d: Option<&MeshPrimitive2d>,
    sprite_desc: Option<&SpriteDesc>,
    gltf_model: Option<&SceneGltfModel>,
    tilemap: Option<&SceneTilemap>,
    collider3d: Option<&Collider3D>,
    helper_scale: Option<f32>,
) -> Vec3 {
    if let Some(prim) = mesh3d {
        return match *prim {
            MeshPrimitive3d::Cube { size } => size * 0.5 + Vec3::splat(0.02),
            MeshPrimitive3d::Sphere { radius } => Vec3::splat(radius.max(0.01) + 0.02),
            MeshPrimitive3d::Plane { size } => Vec3::new(size.x * 0.5, 0.03, size.y * 0.5),
            MeshPrimitive3d::Cylinder { radius, height } => Vec3::new(
                radius.max(0.01) + 0.02,
                height.max(0.01) * 0.5 + 0.02,
                radius.max(0.01) + 0.02,
            ),
        };
    }
    if let Some(model) = gltf_model {
        return Vec3::splat(0.75 * model.scale_multiplier.max(0.1));
    }
    if let Some(prim) = mesh2d {
        return match *prim {
            MeshPrimitive2d::Rectangle { size } => Vec3::new(size.x * 0.5, size.y * 0.5, 0.05),
            MeshPrimitive2d::Circle { radius } => Vec3::new(radius, radius, 0.05),
        };
    }
    if let Some(sprite) = sprite_desc {
        let size = sprite.custom_size.unwrap_or(Vec2::splat(64.0));
        return Vec3::new(size.x * 0.5, size.y * 0.5, 0.05);
    }
    if let Some(tm) = tilemap {
        let s = 48.0 * tm.tile_scale.max(0.1);
        return Vec3::new(s, s, 0.05);
    }
    if let Some(col) = collider3d {
        return collider3d_local_half_extents(col) + Vec3::splat(0.02);
    }
    if let Some(scale) = helper_scale {
        return Vec3::splat(scale * 1.1);
    }
    Vec3::splat(0.25)
}

fn entity_local_half_extents_2d(
    mesh2d: Option<&MeshPrimitive2d>,
    sprite_desc: Option<&SpriteDesc>,
    tilemap: Option<&SceneTilemap>,
    collider2d: Option<&Collider2D>,
    is_helper: bool,
) -> Vec2 {
    if let Some(prim) = mesh2d {
        return match *prim {
            MeshPrimitive2d::Rectangle { size } => size * 0.5 + Vec2::splat(3.0),
            MeshPrimitive2d::Circle { radius } => Vec2::splat(radius + 3.0),
        };
    }
    if let Some(sprite) = sprite_desc {
        let size = sprite.custom_size.unwrap_or(Vec2::splat(64.0));
        return size * 0.5 + Vec2::splat(3.0);
    }
    if let Some(tm) = tilemap {
        return Vec2::splat(48.0 * tm.tile_scale.max(0.1));
    }
    if let Some(col) = collider2d {
        return collider2d_local_half_extents(col) + Vec2::splat(3.0);
    }
    if is_helper {
        return Vec2::splat(22.0);
    }
    Vec2::splat(16.0)
}

fn draw_oriented_box_3d(
    gizmos: &mut Gizmos<EditorOverlayGizmoGroup>,
    tfm: &GlobalTransform,
    half: Vec3,
    color: Color,
) {
    let corners = [
        tfm.transform_point(Vec3::new(-half.x, -half.y, -half.z)),
        tfm.transform_point(Vec3::new(half.x, -half.y, -half.z)),
        tfm.transform_point(Vec3::new(half.x, half.y, -half.z)),
        tfm.transform_point(Vec3::new(-half.x, half.y, -half.z)),
        tfm.transform_point(Vec3::new(-half.x, -half.y, half.z)),
        tfm.transform_point(Vec3::new(half.x, -half.y, half.z)),
        tfm.transform_point(Vec3::new(half.x, half.y, half.z)),
        tfm.transform_point(Vec3::new(-half.x, half.y, half.z)),
    ];
    let edges = [
        (0, 1),
        (1, 2),
        (2, 3),
        (3, 0),
        (4, 5),
        (5, 6),
        (6, 7),
        (7, 4),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];
    for (a, b) in edges {
        gizmos.line(corners[a], corners[b], color);
    }
}

fn draw_oriented_rect_2d(
    gizmos: &mut Gizmos<EditorOverlayGizmoGroup>,
    tfm: &GlobalTransform,
    half: Vec2,
    color: Color,
) {
    let p0 = tfm.transform_point(Vec3::new(-half.x, -half.y, 0.0)).xy();
    let p1 = tfm.transform_point(Vec3::new(half.x, -half.y, 0.0)).xy();
    let p2 = tfm.transform_point(Vec3::new(half.x, half.y, 0.0)).xy();
    let p3 = tfm.transform_point(Vec3::new(-half.x, half.y, 0.0)).xy();
    gizmos.linestrip_2d([p0, p1, p2, p3, p0], color);
}

const WIRE_SEGMENTS: u32 = 48;
const ARC_SEGMENTS: u32 = 16;

/// Points of a half circle (`0..=PI`) in the plane spanned by `axis_a` (cos) and `axis_b` (sin).
fn half_arc_points(center: Vec3, axis_a: Vec3, axis_b: Vec3, radius: f32) -> Vec<Vec3> {
    (0..=ARC_SEGMENTS)
        .map(|i| {
            let theta = core::f32::consts::PI * i as f32 / ARC_SEGMENTS as f32;
            let (sin, cos) = bevy_math::ops::sin_cos(theta);
            center + axis_a * (radius * cos) + axis_b * (radius * sin)
        })
        .collect()
}

fn draw_sphere_wireframe_3d(
    gizmos: &mut Gizmos<EditorOverlayGizmoGroup>,
    center: Vec3,
    rot: Quat,
    radius: f32,
    cam_pos: Option<Vec3>,
    color: Color,
) {
    // `gizmos.circle` lies in the XY plane of its Isometry3d (normal = local +Z).
    for plane in [
        rot,
        rot * Quat::from_rotation_x(core::f32::consts::FRAC_PI_2),
        rot * Quat::from_rotation_y(core::f32::consts::FRAC_PI_2),
    ] {
        gizmos
            .circle(Isometry3d::new(center, plane), radius, color)
            .resolution(WIRE_SEGMENTS);
    }
    // Camera-facing silhouette so the sphere reads as a sphere from any view angle.
    if let Some(cam) = cam_pos {
        let to_cam = cam - center;
        let dist = to_cam.length();
        if radius > 0.0 && dist > radius * 1.02 {
            let normal = to_cam / dist;
            let ratio = (radius / dist).min(0.999);
            let horizon_center = center + normal * (radius * ratio);
            let horizon_radius = radius * (1.0 - ratio * ratio).sqrt();
            gizmos
                .circle(
                    Isometry3d::new(horizon_center, Quat::from_rotation_arc(Vec3::Z, normal)),
                    horizon_radius,
                    color,
                )
                .resolution(WIRE_SEGMENTS);
        }
    }
}

fn draw_cylinder_wireframe_3d(
    gizmos: &mut Gizmos<EditorOverlayGizmoGroup>,
    center: Vec3,
    rot: Quat,
    half_height: f32,
    radius: f32,
    color: Color,
) {
    let up = rot * Vec3::Y;
    let ring_rot = rot * Quat::from_rotation_x(core::f32::consts::FRAC_PI_2);
    for sign in [1.0, -1.0] {
        gizmos
            .circle(
                Isometry3d::new(center + up * (half_height * sign), ring_rot),
                radius,
                color,
            )
            .resolution(WIRE_SEGMENTS);
    }
    for dir in [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z] {
        let side = rot * dir * radius;
        gizmos.line(
            center + side - up * half_height,
            center + side + up * half_height,
            color,
        );
    }
}

fn draw_capsule_wireframe_3d(
    gizmos: &mut Gizmos<EditorOverlayGizmoGroup>,
    center: Vec3,
    rot: Quat,
    half_segment: f32,
    radius: f32,
    color: Color,
) {
    draw_cylinder_wireframe_3d(gizmos, center, rot, half_segment, radius, color);
    let up = rot * Vec3::Y;
    for axis in [rot * Vec3::X, rot * Vec3::Z] {
        gizmos.linestrip(
            half_arc_points(center + up * half_segment, axis, up, radius),
            color,
        );
        gizmos.linestrip(
            half_arc_points(center - up * half_segment, axis, -up, radius),
            color,
        );
    }
}

fn draw_capsule_wireframe_2d(
    gizmos: &mut Gizmos<EditorOverlayGizmoGroup>,
    center: Vec2,
    rot: Quat,
    half_segment: f32,
    radius: f32,
    color: Color,
) {
    let rot2 = bevy_math::Rot2::radians(rot.to_euler(bevy_math::EulerRot::ZYX).0);
    let to_world = |p: Vec2| center + rot2 * p;
    for x in [radius, -radius] {
        gizmos.line_2d(
            to_world(Vec2::new(x, -half_segment)),
            to_world(Vec2::new(x, half_segment)),
            color,
        );
    }
    for sign in [1.0_f32, -1.0] {
        let points = (0..=ARC_SEGMENTS).map(|i| {
            let theta = core::f32::consts::PI * i as f32 / ARC_SEGMENTS as f32;
            let (sin, cos) = bevy_math::ops::sin_cos(theta);
            to_world(Vec2::new(
                radius * cos,
                sign * (half_segment + radius * sin),
            ))
        });
        gizmos.linestrip_2d(points, color);
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Shape-aware outline needs the transform plus every visual/collider descriptor"
)]
fn draw_selection_outline_3d(
    gizmos: &mut Gizmos<EditorOverlayGizmoGroup>,
    global_tfm: &GlobalTransform,
    scale: Vec3,
    rot: Quat,
    center: Vec3,
    cam_pos: Option<Vec3>,
    mesh3d: Option<&MeshPrimitive3d>,
    mesh2d: Option<&MeshPrimitive2d>,
    sprite_desc: Option<&SpriteDesc>,
    gltf_model: Option<&SceneGltfModel>,
    tilemap: Option<&SceneTilemap>,
    collider3d: Option<&Collider3D>,
    helper_scale: Option<f32>,
    color: Color,
) {
    let abs_scale = scale.abs();
    let max_scale = abs_scale.max_element();
    let radial_scale = abs_scale.x.max(abs_scale.z);

    match mesh3d.copied() {
        Some(MeshPrimitive3d::Sphere { radius }) => {
            draw_sphere_wireframe_3d(
                gizmos,
                center,
                rot,
                radius.max(0.01) * max_scale + 0.025,
                cam_pos,
                color,
            );
            return;
        }
        Some(MeshPrimitive3d::Cylinder { radius, height }) => {
            draw_cylinder_wireframe_3d(
                gizmos,
                center,
                rot,
                height.max(0.01) * 0.5 * abs_scale.y + 0.02,
                radius.max(0.01) * radial_scale + 0.02,
                color,
            );
            return;
        }
        _ => {}
    }

    let has_visual = mesh3d.is_some()
        || gltf_model.is_some()
        || mesh2d.is_some()
        || sprite_desc.is_some()
        || tilemap.is_some();
    if !has_visual && helper_scale.is_none() {
        match collider3d {
            Some(Collider3D::Ball(r)) => {
                draw_sphere_wireframe_3d(
                    gizmos,
                    center,
                    rot,
                    r.abs().max(0.02) * max_scale + 0.015,
                    cam_pos,
                    color,
                );
                return;
            }
            Some(Collider3D::Capsule(h, r)) => {
                draw_capsule_wireframe_3d(
                    gizmos,
                    center,
                    rot,
                    h.abs() * abs_scale.y,
                    r.abs().max(0.02) * radial_scale + 0.015,
                    color,
                );
                return;
            }
            Some(Collider3D::Cylinder(h, r)) => {
                draw_cylinder_wireframe_3d(
                    gizmos,
                    center,
                    rot,
                    h.abs().max(0.02) * abs_scale.y + 0.015,
                    r.abs().max(0.02) * radial_scale + 0.015,
                    color,
                );
                return;
            }
            _ => {}
        }
    }

    let half = entity_local_half_extents_3d(
        mesh3d,
        mesh2d,
        sprite_desc,
        gltf_model,
        tilemap,
        collider3d,
        helper_scale,
    );
    draw_oriented_box_3d(gizmos, global_tfm, half, color);
}

#[expect(
    clippy::too_many_arguments,
    reason = "Shape-aware outline needs the transform plus every 2D visual/collider descriptor"
)]
fn draw_selection_outline_2d(
    gizmos: &mut Gizmos<EditorOverlayGizmoGroup>,
    global_tfm: &GlobalTransform,
    scale: Vec3,
    rot: Quat,
    center: Vec3,
    mesh2d: Option<&MeshPrimitive2d>,
    sprite_desc: Option<&SpriteDesc>,
    tilemap: Option<&SceneTilemap>,
    collider2d: Option<&Collider2D>,
    is_helper: bool,
    color: Color,
) {
    let abs_scale = scale.xy().abs();
    let max_scale = abs_scale.max_element();

    if let Some(MeshPrimitive2d::Circle { radius }) = mesh2d.copied() {
        gizmos
            .circle_2d(center.xy(), radius.max(0.5) * max_scale + 3.0, color)
            .resolution(WIRE_SEGMENTS);
        return;
    }

    let has_visual = mesh2d.is_some() || sprite_desc.is_some() || tilemap.is_some();
    if !has_visual && !is_helper {
        match collider2d {
            Some(Collider2D::Ball(r)) => {
                gizmos
                    .circle_2d(center.xy(), r.abs().max(2.0) * max_scale + 3.0, color)
                    .resolution(WIRE_SEGMENTS);
                return;
            }
            Some(Collider2D::Capsule(h, r)) => {
                draw_capsule_wireframe_2d(
                    gizmos,
                    center.xy(),
                    rot,
                    h.abs() * abs_scale.y,
                    r.abs().max(2.0) * abs_scale.x + 3.0,
                    color,
                );
                return;
            }
            _ => {}
        }
    }

    let half = entity_local_half_extents_2d(mesh2d, sprite_desc, tilemap, collider2d, is_helper);
    draw_oriented_rect_2d(gizmos, global_tfm, half, color);
}

fn draw_camera_3d_frustum(
    gizmos: &mut Gizmos<EditorOverlayGizmoGroup>,
    center: Vec3,
    rot: Quat,
    scale: f32,
    color: Color,
) {
    let forward = rot * Vec3::NEG_Z;
    let right = rot * Vec3::X;
    let up = rot * Vec3::Y;
    let far_center = center + forward * (scale * 2.2);
    let w = right * (scale * 1.15);
    let h = up * (scale * 0.72);
    let tl = far_center - w + h;
    let tr = far_center + w + h;
    let br = far_center + w - h;
    let bl = far_center - w - h;

    for corner in [tl, tr, br, bl] {
        gizmos.line(center, corner, color);
    }
    gizmos.line(tl, tr, color);
    gizmos.line(tr, br, color);
    gizmos.line(br, bl, color);
    gizmos.line(bl, tl, color);
    gizmos.line(
        tl + up * (scale * 0.25),
        far_center + h + up * (scale * 0.55),
        color,
    );
    gizmos.line(
        far_center + h + up * (scale * 0.55),
        tr + up * (scale * 0.25),
        color,
    );
}

/// Renders active 3D or 2D transform gizmo handles for top-most selected scene entities.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_transform_gizmos_system(
    config: Res<ViewportConfig>,
    selection: Res<EditorSelection>,
    guid_map: Option<Res<EntityGuidMap>>,
    gizmo_state: Res<TransformGizmoState>,
    brush_tool: Option<Res<engine_terrain::TerrainBrushTool>>,
    mut gizmos: Gizmos<EditorOverlayGizmoGroup>,
    cameras: Query<(&Camera, &Projection, &GlobalTransform), EditorCameraLookupFilter>,
    transforms: Query<(&Transform, &GlobalTransform, Option<&ChildOf>)>,
    scene_entities: Query<&EntityGuid, With<SceneEntity>>,
) {
    if brush_tool.as_deref().is_some_and(engine_terrain::TerrainBrushTool::is_active) {
        return;
    }
    let targets = collect_topmost_selected_targets(
        &selection,
        guid_map.as_deref(),
        &transforms,
        &scene_entities,
    );
    if targets.is_empty() {
        return;
    }

    let active_cam = cameras.iter().find(|(cam, _, _)| cam.is_active);
    let cam_proj = active_cam.map(|(_, p, _)| p);
    let cam_pos = active_cam
        .map(|(_, _, g)| g.translation())
        .unwrap_or(Vec3::ZERO);

    gizmo_state.draw(&mut gizmos, config.camera_mode, cam_proj, cam_pos, &targets);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_and_hover_outline_colors_are_subdued_and_semitransparent() {
        let sel = SELECTION_OUTLINE_COLOR.to_srgba();
        assert!(sel.red < 0.85 && sel.alpha < 0.65 && sel.alpha > 0.3);

        let hov = HOVER_OUTLINE_COLOR.to_srgba();
        assert!(hov.alpha < sel.alpha && hov.alpha > 0.2);
    }
}
