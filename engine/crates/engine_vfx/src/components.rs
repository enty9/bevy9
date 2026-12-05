//! Reflected, scene-serializable ECS components for GPU VFX emitters and 2D dynamic lighting.

use bevy_color::Color;
use bevy_ecs::{component::Component, reflect::ReflectComponent};
use bevy_math::Vec2;
use bevy_reflect::{std_traits::ReflectDefault, Reflect};
use engine_core::AssetUuid;
use serde::{Deserialize, Serialize};

/// Scene component attaching a `.vfx.ron` GPU particle effect to an entity.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component, Default)]
pub struct VfxEmitter {
    /// Persistent [`AssetUuid`] of the `.vfx.ron` asset in `AssetRegistry`.
    #[serde(default)]
    pub effect_uuid: Option<AssetUuid>,
    /// Optional fallback relative path under `assets/` (e.g. `"vfx/sparks.vfx.ron"`).
    #[serde(default)]
    pub effect_path: String,
    /// Whether this emitter is actively spawning and simulating particles.
    #[serde(default = "default_true")]
    pub playing: bool,
    /// Whether repeating bursts/spawning continue indefinitely.
    #[serde(default = "default_true")]
    pub looping: bool,
    /// Runtime multiplier applied to spawn rates (`0.0..=100.0`).
    #[serde(default = "default_one")]
    pub rate_scale: f32,
    /// Runtime multiplier applied to particle initial speeds (`0.0..=100.0`).
    #[serde(default = "default_one")]
    pub speed_scale: f32,
    /// Runtime multiplier applied to particle billboard sizes (`0.0..=100.0`).
    #[serde(default = "default_one")]
    pub size_scale: f32,
    /// Deterministic PRNG seed for GPU particle simulation.
    #[serde(default = "default_seed")]
    pub seed: u32,
    /// Optional prewarm time in seconds applied when the emitter initializes.
    #[serde(default)]
    pub prewarm_secs: f32,
    /// When `true`, particles simulate live in Editor mode as well as PIE/Standalone.
    #[serde(default = "default_true")]
    pub play_in_editor: bool,
}

impl Default for VfxEmitter {
    fn default() -> Self {
        Self {
            effect_uuid: None,
            effect_path: String::new(),
            playing: true,
            looping: true,
            rate_scale: 1.0,
            speed_scale: 1.0,
            size_scale: 1.0,
            seed: default_seed(),
            prewarm_secs: 0.0,
            play_in_editor: true,
        }
    }
}

/// Scene-level configuration for the 2D lighting, normal-map, and soft 2D shadow pass.
///
/// Place one `Lighting2dSettings` component in a 2D scene to customize ambient color,
/// shadow darkness, and Blinn-Phong normal-map specular response when `[vfx].lighting_2d = true`.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component, Default)]
pub struct Lighting2dSettings {
    /// Master toggle for 2D lighting inside this scene (requires `[vfx].lighting_2d = true`).
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Base ambient light color illuminating shadowed 2D regions.
    #[serde(default = "default_ambient_color")]
    pub ambient_color: Color,
    /// Linear multiplier for `ambient_color` (`0.0..=4.0`).
    #[serde(default = "default_ambient_intensity")]
    pub ambient_intensity: f32,
    /// Maximum shadow darkening factor (`0.0` = no shadows, `1.0` = full occlusion).
    #[serde(default = "default_shadow_strength")]
    pub shadow_strength: f32,
    /// Blinn-Phong specular shininess exponent for normal-mapped 2D surfaces.
    #[serde(default = "default_specular_power")]
    pub specular_power: f32,
    /// Specular highlight intensity for normal-mapped 2D surfaces.
    #[serde(default = "default_specular_intensity")]
    pub specular_intensity: f32,
    /// When `true`, applies lighting to empty clear-color background pixels too.
    #[serde(default)]
    pub affect_background: bool,
}

impl Default for Lighting2dSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            ambient_color: default_ambient_color(),
            ambient_intensity: default_ambient_intensity(),
            shadow_strength: default_shadow_strength(),
            specular_power: default_specular_power(),
            specular_intensity: default_specular_intensity(),
            affect_background: false,
        }
    }
}

/// 2D omnidirectional point light supporting normal-map height shading and soft 2D shadows.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component, Default)]
pub struct PointLight2d {
    /// Whether this light contributes to 2D lighting.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Emitted light color.
    #[serde(default = "default_point_light_color")]
    pub color: Color,
    /// Luminous intensity multiplier.
    #[serde(default = "default_point_intensity")]
    pub intensity: f32,
    /// Maximum attenuation radius in 2D world units (pixels).
    #[serde(default = "default_point_radius")]
    pub radius: f32,
    /// Distance attenuation falloff exponent (`>= 0.1`).
    #[serde(default = "default_falloff")]
    pub falloff: f32,
    /// Virtual Z elevation above the 2D plane used when computing normal-map `N · L`.
    #[serde(default = "default_light_height")]
    pub height: f32,
    /// Whether this light casts soft 2D shadows from [`ShadowCaster2d`] entities.
    #[serde(default = "default_true")]
    pub cast_shadows: bool,
    /// Light disc radius in 2D world units controlling penumbra softness (`>= 0`).
    #[serde(default = "default_shadow_softness")]
    pub shadow_softness: f32,
}

impl Default for PointLight2d {
    fn default() -> Self {
        Self {
            enabled: true,
            color: default_point_light_color(),
            intensity: default_point_intensity(),
            radius: default_point_radius(),
            falloff: default_falloff(),
            height: default_light_height(),
            cast_shadows: true,
            shadow_softness: default_shadow_softness(),
        }
    }
}

/// 2D directional cone spotlight supporting normal-map height shading and soft 2D shadows.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component, Default)]
pub struct SpotLight2d {
    /// Whether this spotlight contributes to 2D lighting.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Emitted spotlight color.
    #[serde(default = "default_spot_light_color")]
    pub color: Color,
    /// Luminous intensity multiplier.
    #[serde(default = "default_spot_intensity")]
    pub intensity: f32,
    /// Maximum reach radius in 2D world units.
    #[serde(default = "default_spot_radius")]
    pub radius: f32,
    /// Distance attenuation falloff exponent.
    #[serde(default = "default_spot_falloff")]
    pub falloff: f32,
    /// Virtual Z elevation above the 2D plane for normal-map shading.
    #[serde(default = "default_spot_height")]
    pub height: f32,
    /// Aim angle in degrees (added to entity Z rotation; `0°` points along `+X`).
    #[serde(default)]
    pub direction_deg: f32,
    /// Full-brightness inner cone half-angle in degrees.
    #[serde(default = "default_inner_cone")]
    pub inner_cone_deg: f32,
    /// Outer falloff cone half-angle in degrees.
    #[serde(default = "default_outer_cone")]
    pub outer_cone_deg: f32,
    /// Whether this spotlight casts soft 2D shadows.
    #[serde(default = "default_true")]
    pub cast_shadows: bool,
    /// Light source radius controlling shadow penumbra width.
    #[serde(default = "default_spot_softness")]
    pub shadow_softness: f32,
}

impl Default for SpotLight2d {
    fn default() -> Self {
        Self {
            enabled: true,
            color: default_spot_light_color(),
            intensity: default_spot_intensity(),
            radius: default_spot_radius(),
            falloff: default_spot_falloff(),
            height: default_spot_height(),
            direction_deg: 0.0,
            inner_cone_deg: default_inner_cone(),
            outer_cone_deg: default_outer_cone(),
            cast_shadows: true,
            shadow_softness: default_spot_softness(),
        }
    }
}

/// 2D infinite directional light (sun/moonlight) with normal-map shading and soft shadows.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component, Default)]
pub struct DirectionalLight2d {
    /// Whether this directional light is active.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Emitted light color.
    #[serde(default = "default_dir_light_color")]
    pub color: Color,
    /// Luminous intensity multiplier.
    #[serde(default = "default_dir_intensity")]
    pub intensity: f32,
    /// 2D world direction the light travels toward (normalized during extraction).
    #[serde(default = "default_dir_vec")]
    pub direction: Vec2,
    /// Virtual Z elevation (`0.0..=2.0`) used when shading 2D normal maps.
    #[serde(default = "default_dir_elevation")]
    pub elevation: f32,
    /// Whether this directional light casts soft 2D shadows.
    #[serde(default = "default_true")]
    pub cast_shadows: bool,
    /// Angular softness factor controlling shadow penumbra width.
    #[serde(default = "default_shadow_softness")]
    pub shadow_softness: f32,
    /// Maximum raymarch distance for directional shadows in 2D world units.
    #[serde(default = "default_dir_shadow_distance")]
    pub shadow_distance: f32,
}

impl Default for DirectionalLight2d {
    fn default() -> Self {
        Self {
            enabled: true,
            color: default_dir_light_color(),
            intensity: default_dir_intensity(),
            direction: default_dir_vec(),
            elevation: default_dir_elevation(),
            cast_shadows: true,
            shadow_softness: default_shadow_softness(),
            shadow_distance: default_dir_shadow_distance(),
        }
    }
}

/// Analytical 2D primitive shape used by [`ShadowCaster2d`] for SDF soft-shadow raymarching.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ShadowCaster2dShape {
    /// Oriented rectangle centered at `Transform + offset` with half-extents `[hx, hy]`.
    Box {
        /// Half-width and half-height in local units.
        half_extents: Vec2,
    },
    /// Circle centered at `Transform + offset`.
    Circle {
        /// Radius in local units.
        radius: f32,
    },
    /// Thin wall segment between two local endpoints.
    Segment {
        /// Local start endpoint.
        start: Vec2,
        /// Local end endpoint.
        end: Vec2,
    },
}

impl Default for ShadowCaster2dShape {
    fn default() -> Self {
        Self::Box {
            half_extents: Vec2::splat(32.0),
        }
    }
}

/// 2D soft-shadow occluder attached to walls, props, or sprites.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component, Default)]
pub struct ShadowCaster2d {
    /// Whether this occluder blocks 2D lights.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Analytical occluder primitive.
    #[serde(default)]
    pub shape: ShadowCaster2dShape,
    /// Local 2D offset relative to the entity transform.
    #[serde(default)]
    pub offset: Vec2,
    /// Shadow opacity (`0.0` = transparent, `1.0` = fully opaque shadow).
    #[serde(default = "default_one")]
    pub opacity: f32,
    /// When `false`, pixels inside this caster's own footprint are excluded so its front face stays lit.
    #[serde(default)]
    pub self_shadow: bool,
}

impl Default for ShadowCaster2d {
    fn default() -> Self {
        Self {
            enabled: true,
            shape: ShadowCaster2dShape::default(),
            offset: Vec2::ZERO,
            opacity: 1.0,
            self_shadow: false,
        }
    }
}

/// Tangent-space normal map rendered into the 2D normal G-buffer for per-pixel 2D lighting.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component, Default)]
pub struct NormalMap2d {
    /// Optional normal-map texture [`AssetUuid`] (if `None`, renders a smooth procedural bevel/dome normal).
    #[serde(default)]
    pub texture: Option<AssetUuid>,
    /// Normal relief strength multiplier (`0.0..=4.0`).
    #[serde(default = "default_one")]
    pub strength: f32,
    /// Flips the green channel (`Y`) for DirectX-convention normal maps.
    #[serde(default)]
    pub flip_y: bool,
    /// Optional explicit 2D quad size override; defaults to sprite size or `64×64`.
    #[serde(default)]
    pub size_override: Option<Vec2>,
}

impl Default for NormalMap2d {
    fn default() -> Self {
        Self {
            texture: None,
            strength: 1.0,
            flip_y: false,
            size_override: None,
        }
    }
}

const fn default_true() -> bool {
    true
}

const fn default_one() -> f32 {
    1.0
}

const fn default_seed() -> u32 {
    1337
}

fn default_ambient_color() -> Color {
    Color::srgb(0.14, 0.16, 0.24)
}

const fn default_ambient_intensity() -> f32 {
    0.35
}

const fn default_shadow_strength() -> f32 {
    0.92
}

const fn default_specular_power() -> f32 {
    24.0
}

const fn default_specular_intensity() -> f32 {
    0.35
}

fn default_point_light_color() -> Color {
    Color::srgb(1.0, 0.86, 0.65)
}

const fn default_point_intensity() -> f32 {
    1.6
}

const fn default_point_radius() -> f32 {
    280.0
}

const fn default_falloff() -> f32 {
    1.5
}

const fn default_light_height() -> f32 {
    48.0
}

const fn default_shadow_softness() -> f32 {
    14.0
}

fn default_spot_light_color() -> Color {
    Color::srgb(0.78, 0.90, 1.0)
}

const fn default_spot_intensity() -> f32 {
    2.2
}

const fn default_spot_radius() -> f32 {
    360.0
}

const fn default_spot_falloff() -> f32 {
    1.2
}

const fn default_spot_height() -> f32 {
    56.0
}

const fn default_inner_cone() -> f32 {
    20.0
}

const fn default_outer_cone() -> f32 {
    42.0
}

const fn default_spot_softness() -> f32 {
    10.0
}

fn default_dir_light_color() -> Color {
    Color::srgb(0.95, 0.96, 1.0)
}

const fn default_dir_intensity() -> f32 {
    0.7
}

const fn default_dir_vec() -> Vec2 {
    Vec2::new(0.6, -0.8)
}

const fn default_dir_elevation() -> f32 {
    0.55
}

const fn default_dir_shadow_distance() -> f32 {
    480.0
}
