//! 3D orbit/fly and 2D pan/zoom editor cameras driven by native and forwarded input.

use std::collections::HashSet;

use bevy_camera::{
    Camera, Camera2d, Camera3d, OrthographicProjection, PerspectiveProjection, Projection,
};
use bevy_ecs::{
    component::Component,
    message::MessageReader,
    query::{With, Without},
    resource::Resource,
    system::{Commands, Query, Res, ResMut},
};
use bevy_input::{
    keyboard::KeyCode,
    mouse::{MouseButton, MouseMotion, MouseWheel},
    ButtonInput,
};
use bevy_math::{Quat, Vec2, Vec3};
use bevy_time::Time;
use bevy_transform::components::Transform;
use engine_protocol::{PointerButtonCode, ViewportCameraMode, ViewportInputEvent, ViewportMode};

use crate::{picking::ViewportFrameInput, viewport::ViewportConfig};

/// Marker component for the editor's 3D perspective camera.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct EditorCamera3d;

/// Marker component for the editor's 2D orthographic camera.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct EditorCamera2d;

/// Persistent state for both the 3D and 2D editor cameras.
///
/// Storing both states independently allows switching between 2D and 3D modes
/// without resetting the other camera's position or zoom.
#[derive(Resource, Debug, Clone)]
pub struct EditorCameraState {
    /// 3D orbit pivot target in world space.
    pub focus: Vec3,
    /// 3D yaw angle in radians.
    pub yaw: f32,
    /// 3D pitch angle in radians (clamped inside `[-1.5, 1.5]`).
    pub pitch: f32,
    /// Orbit distance from [`Self::focus`].
    pub distance: f32,
    /// WASD/QE fly speed in world units per second.
    pub fly_speed: f32,
    /// 2D camera center in world XY coordinates.
    pub center_2d: Vec2,
    /// 2D orthographic zoom scale (smaller = zoomed in closer).
    pub zoom_2d: f32,
    left_down: bool,
    right_down: bool,
    middle_down: bool,
    alt_down: bool,
    rmb_fly_engaged: bool,
    held_keys: HashSet<String>,
    fly_velocity: Vec3,
    pan_velocity_2d: Vec2,
    look_velocity: Vec2,
}

impl Default for EditorCameraState {
    fn default() -> Self {
        Self {
            focus: Vec3::new(0.0, 0.5, 0.0),
            yaw: 0.62,
            pitch: -0.42,
            distance: 7.5,
            fly_speed: 6.0,
            center_2d: Vec2::ZERO,
            zoom_2d: 1.0,
            left_down: false,
            right_down: false,
            middle_down: false,
            alt_down: false,
            rmb_fly_engaged: false,
            held_keys: HashSet::new(),
            fly_velocity: Vec3::ZERO,
            pan_velocity_2d: Vec2::ZERO,
            look_velocity: Vec2::ZERO,
        }
    }
}

impl EditorCameraState {
    const NAV_ACCEL_RATE: f32 = 16.0;
    const NAV_DECEL_RATE: f32 = 20.0;
    const KEYBOARD_LOOK_RAD_PER_SEC: f32 = 1.9;
    const KEYBOARD_PAN_2D_SPEED: f32 = 420.0;
    const KEYBOARD_ZOOM_RATE: f32 = 12.0;

    /// Returns `true` when the right mouse button is held down for camera look/fly navigation.
    #[must_use]
    pub const fn is_right_down(&self) -> bool {
        self.right_down
    }

    /// Smoothly frames `point` for both 3D and 2D editor cameras and zeroes drift velocity.
    pub fn focus_on_point(&mut self, point: Vec3, desired_distance: Option<f32>) {
        self.focus = point;
        self.center_2d = point.truncate();
        if let Some(dist) = desired_distance {
            self.distance = dist.clamp(0.4, 250.0);
        }
        self.fly_velocity = Vec3::ZERO;
        self.pan_velocity_2d = Vec2::ZERO;
        self.look_velocity = Vec2::ZERO;
    }

    /// Computes the world [`Transform`] for the 3D editor camera.
    #[must_use]
    pub fn compute_3d_transform(&self) -> Transform {
        let orientation = Quat::from_euler(bevy_math::EulerRot::YXZ, self.yaw, self.pitch, 0.0);
        let offset = orientation * Vec3::new(0.0, 0.0, self.distance.max(0.2));
        Transform::from_translation(self.focus + offset).looking_at(self.focus, Vec3::Y)
    }

    /// Computes the world [`Transform`] for the 2D editor camera.
    #[must_use]
    pub fn compute_2d_transform(&self) -> Transform {
        Transform::from_xyz(self.center_2d.x, self.center_2d.y, 0.0)
    }

    /// Applies discrete forwarded [`ViewportInputEvent`] records and steps one navigation frame.
    pub fn apply_forwarded_events(
        &mut self,
        events: &[ViewportInputEvent],
        camera_mode: ViewportCameraMode,
        dt: f32,
    ) {
        self.ingest_forwarded_events(events, camera_mode);
        self.step_continuous_navigation(camera_mode, dt);
    }

    /// Ingests discrete forwarded [`ViewportInputEvent`] records from the embedded UI `<canvas>`.
    pub fn ingest_forwarded_events(
        &mut self,
        events: &[ViewportInputEvent],
        camera_mode: ViewportCameraMode,
    ) {
        for event in events {
            match event {
                ViewportInputEvent::PointerButton {
                    button,
                    pressed,
                    modifiers,
                    ..
                } => {
                    self.alt_down = modifiers.alt;
                    match button {
                        PointerButtonCode::Left => self.left_down = *pressed,
                        PointerButtonCode::Right => {
                            self.right_down = *pressed;
                            if *pressed {
                                if self.has_held_rmb_fly_key() {
                                    self.rmb_fly_engaged = true;
                                }
                            } else {
                                self.rmb_fly_engaged = false;
                            }
                        }
                        PointerButtonCode::Middle => self.middle_down = *pressed,
                    }
                }
                ViewportInputEvent::PointerMove {
                    delta_x, delta_y, ..
                } => {
                    self.apply_pointer_delta(*delta_x, *delta_y, camera_mode);
                }
                ViewportInputEvent::Wheel { delta_y, .. } => {
                    self.apply_wheel_delta(*delta_y, camera_mode);
                }
                ViewportInputEvent::Key {
                    code,
                    pressed,
                    modifiers,
                } => {
                    self.alt_down = modifiers.alt;
                    if *pressed {
                        match code.as_str() {
                            "NavSpeedUp" => {
                                self.fly_speed = (self.fly_speed * 1.25).clamp(0.5, 200.0);
                            }
                            "NavSpeedDown" => {
                                self.fly_speed = (self.fly_speed / 1.25).clamp(0.5, 200.0);
                            }
                            "NavReset" => {
                                let defaults = Self::default();
                                self.focus = defaults.focus;
                                self.yaw = defaults.yaw;
                                self.pitch = defaults.pitch;
                                self.distance = defaults.distance;
                                self.center_2d = defaults.center_2d;
                                self.zoom_2d = defaults.zoom_2d;
                                self.rmb_fly_engaged = false;
                                self.fly_velocity = Vec3::ZERO;
                                self.pan_velocity_2d = Vec2::ZERO;
                                self.look_velocity = Vec2::ZERO;
                            }
                            _ => {
                                self.held_keys.insert(code.clone());
                                if self.right_down && Self::is_rmb_fly_key_code(code) {
                                    self.rmb_fly_engaged = true;
                                }
                            }
                        }
                    } else {
                        self.held_keys.remove(code);
                    }
                }
                ViewportInputEvent::FocusChanged { focused } => {
                    if !focused {
                        self.left_down = false;
                        self.right_down = false;
                        self.middle_down = false;
                        self.alt_down = false;
                        self.rmb_fly_engaged = false;
                        self.held_keys.clear();
                        self.fly_velocity = Vec3::ZERO;
                        self.pan_velocity_2d = Vec2::ZERO;
                        self.look_velocity = Vec2::ZERO;
                    }
                }
                ViewportInputEvent::Resize { .. } => {}
            }
        }
    }

    /// Advances continuous camera fly, look, pan, and zoom smoothly every frame.
    pub fn step_continuous_navigation(&mut self, camera_mode: ViewportCameraMode, dt: f32) {
        self.step_continuous_navigation_with_native(camera_mode, dt, None);
    }

    fn step_continuous_navigation_with_native(
        &mut self,
        camera_mode: ViewportCameraMode,
        dt: f32,
        native_keys: Option<&ButtonInput<KeyCode>>,
    ) {
        let dt = dt.clamp(0.0, 0.05);
        if dt <= 0.0 {
            return;
        }

        let is_key_held = |held: &HashSet<String>, code: &str, native: KeyCode| {
            held.contains(code) || native_keys.is_some_and(|keys| keys.pressed(native))
        };

        let speed_mul = if self.held_keys.contains("NavFast")
            || is_key_held(&self.held_keys, "ShiftLeft", KeyCode::ShiftLeft)
            || is_key_held(&self.held_keys, "ShiftRight", KeyCode::ShiftRight)
        {
            2.5
        } else {
            1.0
        };

        match camera_mode {
            ViewportCameraMode::Mode3D => {
                // Smooth keyboard look (Vim HJKL / Arrow keys in FLY mode).
                let mut look_input = Vec2::ZERO;
                if self.held_keys.contains("NavLookLeft") {
                    look_input.x += 1.0;
                }
                if self.held_keys.contains("NavLookRight") {
                    look_input.x -= 1.0;
                }
                if self.held_keys.contains("NavLookUp") {
                    look_input.y += 1.0;
                }
                if self.held_keys.contains("NavLookDown") {
                    look_input.y -= 1.0;
                }
                let target_look = if look_input != Vec2::ZERO {
                    look_input.normalize() * Self::KEYBOARD_LOOK_RAD_PER_SEC
                } else {
                    Vec2::ZERO
                };
                let look_rate = if target_look != Vec2::ZERO {
                    Self::NAV_ACCEL_RATE
                } else {
                    Self::NAV_DECEL_RATE
                };
                let look_alpha = 1.0 - bevy_math::ops::exp(-look_rate * dt);
                self.look_velocity = self.look_velocity.lerp(target_look, look_alpha);
                if target_look == Vec2::ZERO && self.look_velocity.length_squared() < 1e-6 {
                    self.look_velocity = Vec2::ZERO;
                }
                if self.look_velocity != Vec2::ZERO {
                    self.rotate_3d_around_eye(
                        self.look_velocity.x * dt,
                        self.look_velocity.y * dt,
                    );
                }

                // Smooth 3D fly movement (RMB + WASD/QE or keyboard-only NavFly*).
                let mut move_dir = Vec3::ZERO;
                if self.held_keys.contains("NavFlyForward")
                    || (self.right_down && is_key_held(&self.held_keys, "KeyW", KeyCode::KeyW))
                {
                    move_dir.z -= 1.0;
                }
                if self.held_keys.contains("NavFlyBack")
                    || (self.right_down && is_key_held(&self.held_keys, "KeyS", KeyCode::KeyS))
                {
                    move_dir.z += 1.0;
                }
                if self.held_keys.contains("NavFlyLeft")
                    || (self.right_down && is_key_held(&self.held_keys, "KeyA", KeyCode::KeyA))
                {
                    move_dir.x -= 1.0;
                }
                if self.held_keys.contains("NavFlyRight")
                    || (self.right_down && is_key_held(&self.held_keys, "KeyD", KeyCode::KeyD))
                {
                    move_dir.x += 1.0;
                }
                if self.held_keys.contains("NavFlyUp")
                    || (self.right_down && is_key_held(&self.held_keys, "KeyE", KeyCode::KeyE))
                {
                    move_dir.y += 1.0;
                }
                if self.held_keys.contains("NavFlyDown")
                    || (self.right_down && is_key_held(&self.held_keys, "KeyQ", KeyCode::KeyQ))
                {
                    move_dir.y -= 1.0;
                }

                let target_vel = if move_dir != Vec3::ZERO {
                    let orientation =
                        Quat::from_euler(bevy_math::EulerRot::YXZ, self.yaw, self.pitch, 0.0);
                    orientation * move_dir.normalize() * (self.fly_speed * speed_mul)
                } else {
                    Vec3::ZERO
                };
                let move_rate = if target_vel != Vec3::ZERO {
                    Self::NAV_ACCEL_RATE
                } else {
                    Self::NAV_DECEL_RATE
                };
                let move_alpha = 1.0 - bevy_math::ops::exp(-move_rate * dt);
                self.fly_velocity = self.fly_velocity.lerp(target_vel, move_alpha);
                if target_vel == Vec3::ZERO && self.fly_velocity.length_squared() < 1e-6 {
                    self.fly_velocity = Vec3::ZERO;
                }
                if self.fly_velocity != Vec3::ZERO {
                    self.focus += self.fly_velocity * dt;
                }
            }
            ViewportCameraMode::Mode2D => {
                let mut pan_dir = Vec2::ZERO;
                if self.held_keys.contains("NavFlyLeft")
                    || self.held_keys.contains("NavLookLeft")
                    || (self.right_down && is_key_held(&self.held_keys, "KeyA", KeyCode::KeyA))
                {
                    pan_dir.x -= 1.0;
                }
                if self.held_keys.contains("NavFlyRight")
                    || self.held_keys.contains("NavLookRight")
                    || (self.right_down && is_key_held(&self.held_keys, "KeyD", KeyCode::KeyD))
                {
                    pan_dir.x += 1.0;
                }
                if self.held_keys.contains("NavFlyForward")
                    || self.held_keys.contains("NavLookUp")
                    || (self.right_down && is_key_held(&self.held_keys, "KeyW", KeyCode::KeyW))
                {
                    pan_dir.y += 1.0;
                }
                if self.held_keys.contains("NavFlyBack")
                    || self.held_keys.contains("NavLookDown")
                    || (self.right_down && is_key_held(&self.held_keys, "KeyS", KeyCode::KeyS))
                {
                    pan_dir.y -= 1.0;
                }

                let target_pan = if pan_dir != Vec2::ZERO {
                    pan_dir.normalize() * (Self::KEYBOARD_PAN_2D_SPEED * self.zoom_2d * speed_mul)
                } else {
                    Vec2::ZERO
                };
                let pan_rate = if target_pan != Vec2::ZERO {
                    Self::NAV_ACCEL_RATE
                } else {
                    Self::NAV_DECEL_RATE
                };
                let pan_alpha = 1.0 - bevy_math::ops::exp(-pan_rate * dt);
                self.pan_velocity_2d = self.pan_velocity_2d.lerp(target_pan, pan_alpha);
                if target_pan == Vec2::ZERO && self.pan_velocity_2d.length_squared() < 1e-4 {
                    self.pan_velocity_2d = Vec2::ZERO;
                }
                if self.pan_velocity_2d != Vec2::ZERO {
                    self.center_2d += self.pan_velocity_2d * dt;
                }
            }
        }

        // Smooth continuous keyboard zoom (works in both 3D and 2D).
        let mut zoom_dir = 0.0_f32;
        if self.held_keys.contains("NavZoomIn") {
            zoom_dir += 1.0;
        }
        if self.held_keys.contains("NavZoomOut") {
            zoom_dir -= 1.0;
        }
        if zoom_dir != 0.0 {
            self.apply_wheel_delta(zoom_dir * Self::KEYBOARD_ZOOM_RATE * dt, camera_mode);
        }
    }

    fn is_rmb_fly_key_code(code: &str) -> bool {
        matches!(code, "KeyW" | "KeyS" | "KeyA" | "KeyD" | "KeyE" | "KeyQ")
    }

    fn has_held_rmb_fly_key(&self) -> bool {
        self.held_keys
            .iter()
            .any(|k| Self::is_rmb_fly_key_code(k.as_str()))
    }

    fn is_3d_fly_active(&self) -> bool {
        if self.rmb_fly_engaged || self.fly_velocity.length_squared() > 1e-4 {
            return true;
        }
        for key in [
            "NavFlyForward",
            "NavFlyBack",
            "NavFlyLeft",
            "NavFlyRight",
            "NavFlyUp",
            "NavFlyDown",
        ] {
            if self.held_keys.contains(key) {
                return true;
            }
        }
        self.right_down && self.has_held_rmb_fly_key()
    }

    fn rotate_3d_around_eye(&mut self, delta_yaw: f32, delta_pitch: f32) {
        let dist = self.distance.max(0.2);
        let old_orientation =
            Quat::from_euler(bevy_math::EulerRot::YXZ, self.yaw, self.pitch, 0.0);
        let eye = self.focus + old_orientation * Vec3::new(0.0, 0.0, dist);
        self.yaw += delta_yaw;
        self.pitch = (self.pitch + delta_pitch).clamp(-1.5, 1.5);
        let new_orientation =
            Quat::from_euler(bevy_math::EulerRot::YXZ, self.yaw, self.pitch, 0.0);
        self.focus = eye - new_orientation * Vec3::new(0.0, 0.0, dist);
    }

    fn apply_pointer_delta(&mut self, delta_x: f32, delta_y: f32, camera_mode: ViewportCameraMode) {
        match camera_mode {
            ViewportCameraMode::Mode3D => {
                if self.right_down {
                    let dyaw = -delta_x * 0.005;
                    let dpitch = -delta_y * 0.005;
                    if self.is_3d_fly_active() {
                        // First-person look around the camera eye while flying with WASD/QE.
                        self.rotate_3d_around_eye(dyaw, dpitch);
                    } else {
                        self.yaw += dyaw;
                        self.pitch = (self.pitch + dpitch).clamp(-1.5, 1.5);
                    }
                } else if self.middle_down || (self.alt_down && self.left_down) {
                    let orientation =
                        Quat::from_euler(bevy_math::EulerRot::YXZ, self.yaw, self.pitch, 0.0);
                    let right = orientation * Vec3::X;
                    let up = orientation * Vec3::Y;
                    let pan_scale = self.distance * 0.0018;
                    self.focus += (-right * delta_x + up * delta_y) * pan_scale;
                }
            }
            ViewportCameraMode::Mode2D => {
                if self.right_down || self.middle_down || (self.alt_down && self.left_down) {
                    self.center_2d.x -= delta_x * self.zoom_2d;
                    self.center_2d.y += delta_y * self.zoom_2d;
                }
            }
        }
    }

    fn apply_wheel_delta(&mut self, delta_y: f32, camera_mode: ViewportCameraMode) {
        if delta_y.abs() <= f32::EPSILON {
            return;
        }
        let factor = bevy_math::ops::exp(-delta_y * 0.1);
        match camera_mode {
            ViewportCameraMode::Mode3D => {
                self.distance = (self.distance * factor).clamp(0.4, 250.0);
            }
            ViewportCameraMode::Mode2D => {
                self.zoom_2d = (self.zoom_2d * factor).clamp(0.05, 20.0);
            }
        }
    }
}

pub(crate) fn spawn_editor_cameras(
    mut commands: Commands,
    config: Res<ViewportConfig>,
    state: Res<EditorCameraState>,
    existing_3d: Query<(), With<EditorCamera3d>>,
    existing_2d: Query<(), With<EditorCamera2d>>,
) {
    if existing_3d.is_empty() {
        commands.spawn((
            EditorCamera3d,
            Camera3d::default(),
            Camera {
                is_active: config.camera_mode == ViewportCameraMode::Mode3D,
                order: 10,
                ..Default::default()
            },
            state.compute_3d_transform(),
            Projection::Perspective(PerspectiveProjection {
                fov: 45.0_f32.to_radians(),
                ..Default::default()
            }),
        ));
    }

    if existing_2d.is_empty() {
        commands.spawn((
            EditorCamera2d,
            Camera2d,
            Camera {
                is_active: config.camera_mode == ViewportCameraMode::Mode2D,
                order: 10,
                ..Default::default()
            },
            state.compute_2d_transform(),
            Projection::Orthographic(OrthographicProjection {
                scale: state.zoom_2d,
                ..OrthographicProjection::default_2d()
            }),
        ));
    }
}

pub(crate) fn sync_editor_camera_activity(
    config: Res<ViewportConfig>,
    mut cam3d: Query<&mut Camera, (With<EditorCamera3d>, Without<EditorCamera2d>)>,
    mut cam2d: Query<&mut Camera, (With<EditorCamera2d>, Without<EditorCamera3d>)>,
) {
    let want_3d = config.camera_mode == ViewportCameraMode::Mode3D;
    for mut camera in &mut cam3d {
        if camera.is_active != want_3d {
            camera.is_active = want_3d;
        }
    }
    for mut camera in &mut cam2d {
        if camera.is_active == want_3d {
            camera.is_active = !want_3d;
        }
    }
}

type EditorCam3dFilter = (With<EditorCamera3d>, Without<EditorCamera2d>);
type EditorCam2dFilter = (With<EditorCamera2d>, Without<EditorCamera3d>);

#[expect(
    clippy::too_many_arguments,
    reason = "Combines forwarded IPC input, optional native OS input, gizmo drag gate, and 2D/3D camera sync"
)]
pub(crate) fn update_editor_cameras(
    config: Res<ViewportConfig>,
    time: Res<Time>,
    mut state: ResMut<EditorCameraState>,
    frame_input: Res<ViewportFrameInput>,
    gizmo_state: Option<Res<crate::gizmo::TransformGizmoState>>,
    mouse_buttons: Option<Res<ButtonInput<MouseButton>>>,
    key_codes: Option<Res<ButtonInput<KeyCode>>>,
    mut mouse_motion: MessageReader<MouseMotion>,
    mut mouse_wheel: MessageReader<MouseWheel>,
    mut cam3d_query: Query<&mut Transform, EditorCam3dFilter>,
    mut cam2d_query: Query<(&mut Transform, &mut Projection), EditorCam2dFilter>,
) {
    let dt = time.delta_secs();
    let gizmo_dragging = gizmo_state
        .as_deref()
        .is_some_and(crate::gizmo::TransformGizmoState::is_dragging);

    if !frame_input.events.is_empty() {
        if gizmo_dragging {
            let filtered: Vec<ViewportInputEvent> = frame_input
                .events
                .iter()
                .filter(|event| !matches!(event, ViewportInputEvent::PointerMove { .. }))
                .cloned()
                .collect();
            if !filtered.is_empty() {
                state.ingest_forwarded_events(&filtered, config.camera_mode);
            }
        } else {
            state.ingest_forwarded_events(&frame_input.events, config.camera_mode);
        }
    }

    let native_keys_ref = if config.mode == ViewportMode::NativeWindow {
        if let Some(buttons) = mouse_buttons.as_deref() {
            state.left_down = buttons.pressed(MouseButton::Left);
            state.right_down = buttons.pressed(MouseButton::Right);
            state.middle_down = buttons.pressed(MouseButton::Middle);
            if !state.right_down {
                state.rmb_fly_engaged = false;
            }
        }
        if let Some(keys) = key_codes.as_deref() {
            state.alt_down = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
            if state.right_down
                && [
                    KeyCode::KeyW,
                    KeyCode::KeyS,
                    KeyCode::KeyA,
                    KeyCode::KeyD,
                    KeyCode::KeyE,
                    KeyCode::KeyQ,
                ]
                .iter()
                .any(|key| keys.pressed(*key))
            {
                state.rmb_fly_engaged = true;
            }
        }

        let mut delta = Vec2::ZERO;
        for motion in mouse_motion.read() {
            delta += motion.delta;
        }
        if !gizmo_dragging && delta != Vec2::ZERO {
            state.apply_pointer_delta(delta.x, delta.y, config.camera_mode);
        }

        let mut wheel_y = 0.0;
        for wheel in mouse_wheel.read() {
            wheel_y += wheel.y;
        }
        if !gizmo_dragging && wheel_y.abs() > f32::EPSILON {
            state.apply_wheel_delta(wheel_y, config.camera_mode);
        }
        key_codes.as_deref()
    } else {
        mouse_motion.clear();
        mouse_wheel.clear();
        None
    };

    // Always integrate continuous keyboard/fly movement every frame even when no new
    // discrete input events arrived on this frame (fixes jerky WASD+RMB movement).
    state.step_continuous_navigation_with_native(config.camera_mode, dt, native_keys_ref);

    let desired_3d = state.compute_3d_transform();
    for mut transform in &mut cam3d_query {
        if *transform != desired_3d {
            *transform = desired_3d;
        }
    }

    let desired_2d = state.compute_2d_transform();
    for (mut transform, mut projection) in &mut cam2d_query {
        if *transform != desired_2d {
            *transform = desired_2d;
        }
        if let Projection::Orthographic(ortho) = projection.as_ref()
            && ortho.scale != state.zoom_2d
            && let Projection::Orthographic(ortho_mut) = &mut *projection
        {
            ortho_mut.scale = state.zoom_2d;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_protocol::InputModifiers;

    #[test]
    fn forwarded_input_orbits_and_zooms_3d_without_clobbering_2d() {
        let mut state = EditorCameraState::default();
        let initial_yaw = state.yaw;
        let initial_dist = state.distance;
        let initial_2d_center = state.center_2d;
        let initial_2d_zoom = state.zoom_2d;

        state.apply_forwarded_events(
            &[
                ViewportInputEvent::PointerButton {
                    button: PointerButtonCode::Right,
                    pressed: true,
                    x: 100.0,
                    y: 100.0,
                    modifiers: InputModifiers::default(),
                },
                ViewportInputEvent::PointerMove {
                    x: 140.0,
                    y: 110.0,
                    delta_x: 40.0,
                    delta_y: 10.0,
                },
                ViewportInputEvent::Wheel {
                    delta_x: 0.0,
                    delta_y: 2.0,
                    modifiers: InputModifiers::default(),
                },
                ViewportInputEvent::PointerButton {
                    button: PointerButtonCode::Right,
                    pressed: false,
                    x: 140.0,
                    y: 110.0,
                    modifiers: InputModifiers::default(),
                },
            ],
            ViewportCameraMode::Mode3D,
            1.0 / 60.0,
        );

        assert!(state.yaw < initial_yaw);
        assert!(state.distance < initial_dist);
        assert_eq!(state.center_2d, initial_2d_center);
        assert_eq!(state.zoom_2d, initial_2d_zoom);
    }

    #[test]
    fn forwarded_input_pans_and_zooms_2d_independently() {
        let mut state = EditorCameraState::default();
        let initial_focus = state.focus;

        state.apply_forwarded_events(
            &[
                ViewportInputEvent::PointerButton {
                    button: PointerButtonCode::Middle,
                    pressed: true,
                    x: 50.0,
                    y: 50.0,
                    modifiers: InputModifiers::default(),
                },
                ViewportInputEvent::PointerMove {
                    x: 70.0,
                    y: 30.0,
                    delta_x: 20.0,
                    delta_y: -20.0,
                },
                ViewportInputEvent::Wheel {
                    delta_x: 0.0,
                    delta_y: -1.5,
                    modifiers: InputModifiers::default(),
                },
            ],
            ViewportCameraMode::Mode2D,
            1.0 / 60.0,
        );

        assert_eq!(state.center_2d, Vec2::new(-20.0, -20.0));
        assert!(state.zoom_2d > 1.0);
        assert_eq!(state.focus, initial_focus);
    }

    #[test]
    fn rmb_wasd_moves_continuously_and_smoothly_across_eventless_frames() {
        let mut state = EditorCameraState {
            yaw: 0.0,
            pitch: 0.0,
            focus: Vec3::ZERO,
            ..Default::default()
        };
        let dt = 1.0 / 60.0;

        // Press RMB and W once (UI suppresses repeat keydowns).
        state.ingest_forwarded_events(
            &[
                ViewportInputEvent::PointerButton {
                    button: PointerButtonCode::Right,
                    pressed: true,
                    x: 200.0,
                    y: 200.0,
                    modifiers: InputModifiers::default(),
                },
                ViewportInputEvent::Key {
                    code: "KeyW".to_owned(),
                    pressed: true,
                    modifiers: InputModifiers::default(),
                },
            ],
            ViewportCameraMode::Mode3D,
        );

        let mut prev_z = state.focus.z;
        let mut prev_step = 0.0_f32;
        for frame in 0..30 {
            // No new events arrive while holding W!
            state.step_continuous_navigation(ViewportCameraMode::Mode3D, dt);
            let step = prev_z - state.focus.z;
            assert!(
                step > 0.0,
                "camera must keep advancing forward on eventless frame {frame}"
            );
            if frame < 10 {
                assert!(
                    step >= prev_step - 1e-5,
                    "smooth acceleration must monotonically ramp up (frame {frame}: {step} vs {prev_step})"
                );
            }
            prev_z = state.focus.z;
            prev_step = step;
        }
        assert!(state.focus.z < -2.0, "camera should cover steady distance over 0.5s");

        // Releasing W smoothly decelerates to rest.
        state.ingest_forwarded_events(
            &[ViewportInputEvent::Key {
                code: "KeyW".to_owned(),
                pressed: false,
                modifiers: InputModifiers::default(),
            }],
            ViewportCameraMode::Mode3D,
        );
        for _ in 0..60 {
            state.step_continuous_navigation(ViewportCameraMode::Mode3D, dt);
        }
        let rested_z = state.focus.z;
        state.step_continuous_navigation(ViewportCameraMode::Mode3D, dt);
        assert_eq!(state.focus.z, rested_z, "camera must come to a complete smooth stop");
    }

    #[test]
    fn keyboard_only_vim_fly_navigates_3d_and_2d_without_mouse() {
        let mut state = EditorCameraState {
            yaw: 0.0,
            pitch: 0.0,
            focus: Vec3::ZERO,
            distance: 8.0,
            ..Default::default()
        };
        let dt = 1.0 / 60.0;

        // Fly forward + look right + speed up without pressing RMB.
        state.ingest_forwarded_events(
            &[
                ViewportInputEvent::Key {
                    code: "NavSpeedUp".to_owned(),
                    pressed: true,
                    modifiers: InputModifiers::default(),
                },
                ViewportInputEvent::Key {
                    code: "NavFlyForward".to_owned(),
                    pressed: true,
                    modifiers: InputModifiers::default(),
                },
                ViewportInputEvent::Key {
                    code: "NavLookRight".to_owned(),
                    pressed: true,
                    modifiers: InputModifiers::default(),
                },
                ViewportInputEvent::Key {
                    code: "NavZoomIn".to_owned(),
                    pressed: true,
                    modifiers: InputModifiers::default(),
                },
            ],
            ViewportCameraMode::Mode3D,
        );
        assert!(state.fly_speed > 6.0);
        assert!(!state.is_right_down());

        for _ in 0..20 {
            state.step_continuous_navigation(ViewportCameraMode::Mode3D, dt);
        }
        assert!(state.yaw < 0.0, "NavLookRight rotates yaw smoothly without RMB");
        assert!(state.distance < 8.0, "NavZoomIn reduces orbit distance");
        assert!(state.focus.length() > 0.5, "NavFlyForward translates smoothly without RMB");

        // 2D keyboard panning & focus_on_point.
        state.ingest_forwarded_events(
            &[ViewportInputEvent::FocusChanged { focused: false }],
            ViewportCameraMode::Mode2D,
        );
        state.focus_on_point(Vec3::new(10.0, 20.0, 30.0), Some(5.0));
        assert_eq!(state.focus, Vec3::new(10.0, 20.0, 30.0));
        assert_eq!(state.center_2d, Vec2::new(10.0, 20.0));
        assert_eq!(state.distance, 5.0);

        state.ingest_forwarded_events(
            &[ViewportInputEvent::Key {
                code: "NavFlyRight".to_owned(),
                pressed: true,
                modifiers: InputModifiers::default(),
            }],
            ViewportCameraMode::Mode2D,
        );
        for _ in 0..15 {
            state.step_continuous_navigation(ViewportCameraMode::Mode2D, dt);
        }
        assert!(state.center_2d.x > 10.0, "2D camera pans smoothly via keyboard nav");
    }

    #[test]
    fn rmb_fly_keeps_eye_pivot_look_after_releasing_wasd_until_rmb_release() {
        let mut state = EditorCameraState {
            yaw: 0.0,
            pitch: 0.0,
            focus: Vec3::ZERO,
            distance: 8.0,
            ..Default::default()
        };
        let dt = 1.0 / 60.0;

        // Hold RMB + W, fly briefly, then release W while keeping RMB held.
        state.ingest_forwarded_events(
            &[
                ViewportInputEvent::PointerButton {
                    button: PointerButtonCode::Right,
                    pressed: true,
                    x: 100.0,
                    y: 100.0,
                    modifiers: InputModifiers::default(),
                },
                ViewportInputEvent::Key {
                    code: "KeyW".to_owned(),
                    pressed: true,
                    modifiers: InputModifiers::default(),
                },
            ],
            ViewportCameraMode::Mode3D,
        );
        for _ in 0..10 {
            state.step_continuous_navigation(ViewportCameraMode::Mode3D, dt);
        }
        state.ingest_forwarded_events(
            &[ViewportInputEvent::Key {
                code: "KeyW".to_owned(),
                pressed: false,
                modifiers: InputModifiers::default(),
            }],
            ViewportCameraMode::Mode3D,
        );
        // Wait until velocity decays completely to zero while RMB is still held.
        for _ in 0..60 {
            state.step_continuous_navigation(ViewportCameraMode::Mode3D, dt);
        }

        let eye_before_look = state.compute_3d_transform().translation;
        state.ingest_forwarded_events(
            &[ViewportInputEvent::PointerMove {
                x: 220.0,
                y: 130.0,
                delta_x: 120.0,
                delta_y: 30.0,
            }],
            ViewportCameraMode::Mode3D,
        );
        let eye_after_look = state.compute_3d_transform().translation;
        assert!(
            eye_before_look.distance(eye_after_look) < 1e-4,
            "pausing WASD while holding RMB must stay in eye-pivot look (drifted {})",
            eye_before_look.distance(eye_after_look)
        );

        // Releasing RMB resets the fly latch so a subsequent pure RMB drag orbits focus again.
        state.ingest_forwarded_events(
            &[
                ViewportInputEvent::PointerButton {
                    button: PointerButtonCode::Right,
                    pressed: false,
                    x: 220.0,
                    y: 130.0,
                    modifiers: InputModifiers::default(),
                },
                ViewportInputEvent::PointerButton {
                    button: PointerButtonCode::Right,
                    pressed: true,
                    x: 220.0,
                    y: 130.0,
                    modifiers: InputModifiers::default(),
                },
            ],
            ViewportCameraMode::Mode3D,
        );
        let focus_before_orbit = state.focus;
        state.ingest_forwarded_events(
            &[ViewportInputEvent::PointerMove {
                x: 320.0,
                y: 130.0,
                delta_x: 100.0,
                delta_y: 0.0,
            }],
            ViewportCameraMode::Mode3D,
        );
        assert_eq!(
            state.focus, focus_before_orbit,
            "pure RMB drag after releasing fly should orbit around focus"
        );
    }
}
