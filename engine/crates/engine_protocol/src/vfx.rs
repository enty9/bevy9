//! Shared wire types and BRP contracts for GPU VFX particle systems (`.vfx.ron`) and 2D lighting telemetry.

use engine_core::{AssetUuid, EntityGuid};
use serde::{Deserialize, Serialize};

/// Current schema version of `.vfx.ron` particle effect assets.
pub const VFX_EFFECT_VERSION: u32 = 1;

/// Canonical file suffix for VFX particle effect assets.
pub const VFX_FILE_SUFFIX: &str = ".vfx.ron";

/// BRP method name for loading a `.vfx.ron` effect asset (or starter template if absent).
pub const METHOD_VFX_LOAD: &str = "engine.vfx.load";

/// BRP method name for validating a [`VfxEffectSpec`] without writing to disk.
pub const METHOD_VFX_VALIDATE: &str = "engine.vfx.validate";

/// BRP method name for validating and atomically saving a `.vfx.ron` effect asset.
pub const METHOD_VFX_SAVE: &str = "engine.vfx.save";

/// BRP method name for running a deterministic simulation preview of a [`VfxEffectSpec`].
pub const METHOD_VFX_PREVIEW: &str = "engine.vfx.preview";

/// BRP method name for querying live GPU particle and 2D lighting runtime statistics.
pub const METHOD_VFX_STATS: &str = "engine.vfx.stats";

/// BRP method name for firing an immediate particle burst on one or all live emitters.
pub const METHOD_VFX_BURST: &str = "engine.vfx.burst";

/// Dimensional rendering space of a VFX effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum VfxSpace {
    /// 3D world-space camera-facing billboards depth-tested against 3D geometry.
    #[default]
    Mode3D,
    /// 2D XY-plane sprites rendered in the 2D pipeline.
    Mode2D,
}

impl VfxSpace {
    /// Returns the canonical wire string (`"3d"` or `"2d"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mode3D => "3d",
            Self::Mode2D => "2d",
        }
    }
}

impl Serialize for VfxSpace {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for VfxSpace {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        match raw.trim().to_ascii_lowercase().as_str() {
            "3d" | "mode3d" => Ok(Self::Mode3D),
            "2d" | "mode2d" => Ok(Self::Mode2D),
            other => Err(serde::de::Error::unknown_variant(other, &["3d", "2d"])),
        }
    }
}

/// Simulation coordinate frame for particles belonging to an emitter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VfxSimSpace {
    /// Particles detach into world space after spawning.
    #[default]
    World,
    /// Particles move rigidly with the owning emitter transform.
    Local,
}

/// GPU blend mode used when drawing particle billboards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VfxBlendMode {
    /// Standard straight-alpha transparency (`src * a + dst * (1 - a)`).
    #[default]
    Alpha,
    /// Additive emissive glow (`src * a + dst`).
    Additive,
    /// Premultiplied alpha compositing (`src + dst * (1 - a)`).
    Premultiplied,
}

/// Initial spatial volume from which newly spawned particles are sampled.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum VfxSpawnShape {
    /// Spawn directly at the emitter origin.
    Point,
    /// Spawn inside or on the surface of a 3D sphere.
    Sphere {
        /// Sphere radius in world units.
        radius: f32,
        /// When `true`, particles spawn only on the spherical shell.
        #[serde(default)]
        shell_only: bool,
    },
    /// Spawn inside an axis-aligned 3D box centered at the emitter.
    Box {
        /// Half-size along `[x, y, z]`.
        half_extents: [f32; 3],
    },
    /// Spawn within a cone aligned along `initial_direction`.
    Cone {
        /// Half-opening angle in degrees (`0..=89`).
        angle_deg: f32,
        /// Base emitter disk radius.
        radius: f32,
    },
    /// Spawn inside or on the perimeter of a 2D circle in the XY plane.
    #[serde(rename = "circle_2d")]
    Circle2D {
        /// Circle radius in 2D world units.
        radius: f32,
        /// When `true`, particles spawn on the circumference only.
        #[serde(default)]
        edge_only: bool,
    },
}

impl Default for VfxSpawnShape {
    fn default() -> Self {
        Self::Sphere {
            radius: 0.25,
            shell_only: false,
        }
    }
}

/// Single keyframe on a normalized-lifetime scalar curve (`time` in `0..=1`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FloatCurveKey {
    /// Normalized particle lifetime `[0.0, 1.0]`.
    pub time: f32,
    /// Curve multiplier value at `time`.
    pub value: f32,
}

/// Piecewise-linear scalar curve sampled over normalized particle lifetime `[0, 1]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FloatCurve {
    /// Keyframes sorted by ascending `time`.
    pub keys: Vec<FloatCurveKey>,
}

impl FloatCurve {
    /// Constant curve returning `value` across the entire lifetime.
    #[must_use]
    pub fn constant(value: f32) -> Self {
        Self {
            keys: vec![
                FloatCurveKey { time: 0.0, value },
                FloatCurveKey { time: 1.0, value },
            ],
        }
    }

    /// Linear ramp from `start` at `t = 0` to `end` at `t = 1`.
    #[must_use]
    pub fn linear(start: f32, end: f32) -> Self {
        Self {
            keys: vec![
                FloatCurveKey {
                    time: 0.0,
                    value: start,
                },
                FloatCurveKey {
                    time: 1.0,
                    value: end,
                },
            ],
        }
    }
}

impl Default for FloatCurve {
    fn default() -> Self {
        Self::constant(1.0)
    }
}

/// Single RGBA stop on a normalized-lifetime color gradient (`time` in `0..=1`, sRGB channels).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ColorGradientStop {
    /// Normalized particle lifetime `[0.0, 1.0]`.
    pub time: f32,
    /// sRGB RGBA color `[r, g, b, a]` in `0..=1` (HDR values `> 1` allowed for additive glow).
    pub color: [f32; 4],
}

/// Piecewise-linear RGBA gradient sampled over normalized particle lifetime `[0, 1]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColorGradient {
    /// Color stops sorted by ascending `time`.
    pub stops: Vec<ColorGradientStop>,
}

impl Default for ColorGradient {
    fn default() -> Self {
        Self {
            stops: vec![
                ColorGradientStop {
                    time: 0.0,
                    color: [1.0, 0.92, 0.65, 1.0],
                },
                ColorGradientStop {
                    time: 0.65,
                    color: [1.0, 0.42, 0.12, 0.85],
                },
                ColorGradientStop {
                    time: 1.0,
                    color: [0.35, 0.10, 0.05, 0.0],
                },
            ],
        }
    }
}

/// Analytical infinite collision plane evaluated directly in the GPU particle compute shader.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CollisionPlane {
    /// Point lying on the plane.
    pub origin: [f32; 3],
    /// Outward surface normal (normalized during compilation/upload).
    pub normal: [f32; 3],
}

impl Default for CollisionPlane {
    fn default() -> Self {
        Self {
            origin: [0.0, 0.0, 0.0],
            normal: [0.0, 1.0, 0.0],
        }
    }
}

/// Composable Niagara-style particle simulation/rendering module executed on the GPU.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum VfxModuleSpec {
    /// Constant directional acceleration (e.g. `[0.0, -9.81, 0.0]`).
    Gravity {
        /// Acceleration vector in world units per second squared.
        acceleration: [f32; 3],
    },
    /// Linear aerodynamic velocity damping (`vel *= max(0, 1 - coefficient * dt)`).
    Drag {
        /// Damping coefficient (`>= 0`).
        coefficient: f32,
    },
    /// Procedural 3D curl-like turbulence force field evaluated per particle on the GPU.
    Turbulence {
        /// Acceleration amplitude of the noise field.
        strength: f32,
        /// Spatial frequency of the noise field.
        frequency: f32,
        /// Temporal phase scroll speed.
        scroll_speed: f32,
    },
    /// Rotational swirl around an axis plus optional radial pull toward the emitter axis.
    Vortex {
        /// Axis of rotation.
        axis: [f32; 3],
        /// Tangential acceleration strength.
        strength: f32,
        /// Inward radial attraction strength.
        pull: f32,
    },
    /// Scales particle billboard size over normalized lifetime `[0, 1]`.
    SizeOverLifetime {
        /// Curve multiplying initial particle size.
        curve: FloatCurve,
    },
    /// Modulates particle RGBA color and alpha over normalized lifetime `[0, 1]`.
    ColorOverLifetime {
        /// Gradient evaluated across normalized lifetime.
        gradient: ColorGradient,
    },
    /// Multiplies effective particle velocity over normalized lifetime `[0, 1]`.
    VelocityOverLifetime {
        /// Curve multiplying velocity during integration.
        curve: FloatCurve,
    },
    /// Collides particles against analytical planes and optional scene physics colliders on the GPU.
    Collision {
        /// Explicit collision planes authored inside this effect.
        #[serde(default)]
        planes: Vec<CollisionPlane>,
        /// Also include live scene `Collider3D` / `Collider2D` primitives in GPU collision buffer.
        #[serde(default = "default_true")]
        collide_scene: bool,
        /// Bounce elasticity `[0.0, 1.5]`.
        restitution: f32,
        /// Tangential friction `[0.0, 1.0]`.
        friction: f32,
        /// Immediately despawn particle on first contact.
        #[serde(default)]
        kill_on_hit: bool,
    },
}

const fn default_true() -> bool {
    true
}

/// Configuration of a single GPU particle emitter inside a [`VfxEffectSpec`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VfxEmitterSpec {
    /// Stable emitter identifier unique inside the effect.
    pub id: String,
    /// Human-readable emitter label in the VFX Editor.
    pub name: String,
    /// Whether this emitter is active.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Maximum concurrent particles allocated in this emitter's GPU storage buffer.
    pub capacity: u32,
    /// Continuous spawn rate in particles per second.
    pub spawn_rate: f32,
    /// Number of particles emitted immediately on start/burst.
    #[serde(default)]
    pub burst_count: u32,
    /// Optional repeating burst period in seconds (`0.0` = single burst on start).
    #[serde(default)]
    pub burst_interval: f32,
    /// Minimum particle lifetime in seconds.
    pub lifetime_min: f32,
    /// Maximum particle lifetime in seconds.
    pub lifetime_max: f32,
    /// Initial spatial spawn shape.
    #[serde(default)]
    pub shape: VfxSpawnShape,
    /// Minimum initial launch speed.
    pub initial_speed_min: f32,
    /// Maximum initial launch speed.
    pub initial_speed_max: f32,
    /// Preferred initial emission direction `[x, y, z]`.
    pub initial_direction: [f32; 3],
    /// Minimum initial particle billboard size.
    pub initial_size_min: f32,
    /// Maximum initial particle billboard size.
    pub initial_size_max: f32,
    /// Minimum initial Z rotation in degrees.
    #[serde(default)]
    pub initial_rotation_min_deg: f32,
    /// Maximum initial Z rotation in degrees.
    #[serde(default)]
    pub initial_rotation_max_deg: f32,
    /// Minimum angular velocity in degrees per second.
    #[serde(default)]
    pub angular_velocity_min_deg: f32,
    /// Maximum angular velocity in degrees per second.
    #[serde(default)]
    pub angular_velocity_max_deg: f32,
    /// GPU alpha/additive blending mode.
    #[serde(default)]
    pub blend_mode: VfxBlendMode,
    /// Optional sprite/particle texture referenced by persistent [`AssetUuid`].
    #[serde(default)]
    pub texture: Option<AssetUuid>,
    /// Ordered stack of Niagara-style simulation/curve/collision modules.
    #[serde(default)]
    pub modules: Vec<VfxModuleSpec>,
}

/// Top-level `.vfx.ron` asset describing a multi-emitter GPU particle system.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VfxEffectSpec {
    /// Asset schema version ([`VFX_EFFECT_VERSION`]).
    #[serde(default = "default_vfx_version")]
    pub schema_version: u32,
    /// Human-readable effect name.
    pub name: String,
    /// Dimensional rendering space (`mode3_d` or `mode2_d`).
    #[serde(default)]
    pub space: VfxSpace,
    /// Coordinate space for particle motion (`world` or `local`).
    #[serde(default)]
    pub sim_space: VfxSimSpace,
    /// Emitters composed into this effect.
    pub emitters: Vec<VfxEmitterSpec>,
}

const fn default_vfx_version() -> u32 {
    VFX_EFFECT_VERSION
}

impl VfxEffectSpec {
    /// Starter 3D GPU sparks effect with gravity, turbulence, lifetime curves, and floor collision.
    #[must_use]
    pub fn starter_sparks_3d() -> Self {
        Self {
            schema_version: VFX_EFFECT_VERSION,
            name: "Sparks 3D".to_owned(),
            space: VfxSpace::Mode3D,
            sim_space: VfxSimSpace::World,
            emitters: vec![VfxEmitterSpec {
                id: "sparks".to_owned(),
                name: "Sparks".to_owned(),
                enabled: true,
                capacity: 4096,
                spawn_rate: 180.0,
                burst_count: 64,
                burst_interval: 0.0,
                lifetime_min: 0.6,
                lifetime_max: 1.6,
                shape: VfxSpawnShape::Cone {
                    angle_deg: 28.0,
                    radius: 0.15,
                },
                initial_speed_min: 2.5,
                initial_speed_max: 5.5,
                initial_direction: [0.0, 1.0, 0.0],
                initial_size_min: 0.07,
                initial_size_max: 0.16,
                initial_rotation_min_deg: 0.0,
                initial_rotation_max_deg: 360.0,
                angular_velocity_min_deg: -180.0,
                angular_velocity_max_deg: 180.0,
                blend_mode: VfxBlendMode::Additive,
                texture: None,
                modules: vec![
                    VfxModuleSpec::Gravity {
                        acceleration: [0.0, -9.81, 0.0],
                    },
                    VfxModuleSpec::Drag { coefficient: 0.45 },
                    VfxModuleSpec::Turbulence {
                        strength: 1.6,
                        frequency: 1.4,
                        scroll_speed: 1.2,
                    },
                    VfxModuleSpec::SizeOverLifetime {
                        curve: FloatCurve {
                            keys: vec![
                                FloatCurveKey {
                                    time: 0.0,
                                    value: 0.4,
                                },
                                FloatCurveKey {
                                    time: 0.15,
                                    value: 1.0,
                                },
                                FloatCurveKey {
                                    time: 1.0,
                                    value: 0.0,
                                },
                            ],
                        },
                    },
                    VfxModuleSpec::ColorOverLifetime {
                        gradient: ColorGradient::default(),
                    },
                    VfxModuleSpec::Collision {
                        planes: vec![CollisionPlane {
                            origin: [0.0, 0.0, 0.0],
                            normal: [0.0, 1.0, 0.0],
                        }],
                        collide_scene: true,
                        restitution: 0.55,
                        friction: 0.2,
                        kill_on_hit: false,
                    },
                ],
            }],
        }
    }

    /// Starter 3D campfire/flame effect with vortex swirl and rising embers.
    #[must_use]
    pub fn starter_fire_3d() -> Self {
        Self {
            schema_version: VFX_EFFECT_VERSION,
            name: "Campfire 3D".to_owned(),
            space: VfxSpace::Mode3D,
            sim_space: VfxSimSpace::World,
            emitters: vec![
                VfxEmitterSpec {
                    id: "flames".to_owned(),
                    name: "Flames".to_owned(),
                    enabled: true,
                    capacity: 2048,
                    spawn_rate: 120.0,
                    burst_count: 0,
                    burst_interval: 0.0,
                    lifetime_min: 0.45,
                    lifetime_max: 0.95,
                    shape: VfxSpawnShape::Sphere {
                        radius: 0.22,
                        shell_only: false,
                    },
                    initial_speed_min: 0.8,
                    initial_speed_max: 1.9,
                    initial_direction: [0.0, 1.0, 0.0],
                    initial_size_min: 0.25,
                    initial_size_max: 0.55,
                    initial_rotation_min_deg: 0.0,
                    initial_rotation_max_deg: 360.0,
                    angular_velocity_min_deg: -60.0,
                    angular_velocity_max_deg: 60.0,
                    blend_mode: VfxBlendMode::Additive,
                    texture: None,
                    modules: vec![
                        VfxModuleSpec::Gravity {
                            acceleration: [0.0, 2.2, 0.0],
                        },
                        VfxModuleSpec::Turbulence {
                            strength: 1.8,
                            frequency: 2.0,
                            scroll_speed: 2.5,
                        },
                        VfxModuleSpec::Vortex {
                            axis: [0.0, 1.0, 0.0],
                            strength: 1.2,
                            pull: 0.4,
                        },
                        VfxModuleSpec::SizeOverLifetime {
                            curve: FloatCurve {
                                keys: vec![
                                    FloatCurveKey {
                                        time: 0.0,
                                        value: 0.6,
                                    },
                                    FloatCurveKey {
                                        time: 0.3,
                                        value: 1.2,
                                    },
                                    FloatCurveKey {
                                        time: 1.0,
                                        value: 0.1,
                                    },
                                ],
                            },
                        },
                        VfxModuleSpec::ColorOverLifetime {
                            gradient: ColorGradient {
                                stops: vec![
                                    ColorGradientStop {
                                        time: 0.0,
                                        color: [1.0, 0.95, 0.6, 0.9],
                                    },
                                    ColorGradientStop {
                                        time: 0.4,
                                        color: [1.0, 0.35, 0.05, 0.8],
                                    },
                                    ColorGradientStop {
                                        time: 1.0,
                                        color: [0.2, 0.02, 0.0, 0.0],
                                    },
                                ],
                            },
                        },
                    ],
                },
                VfxEmitterSpec {
                    id: "embers".to_owned(),
                    name: "Embers".to_owned(),
                    enabled: true,
                    capacity: 1024,
                    spawn_rate: 32.0,
                    burst_count: 16,
                    burst_interval: 0.0,
                    lifetime_min: 1.0,
                    lifetime_max: 2.4,
                    shape: VfxSpawnShape::Sphere {
                        radius: 0.35,
                        shell_only: true,
                    },
                    initial_speed_min: 1.2,
                    initial_speed_max: 2.6,
                    initial_direction: [0.0, 1.0, 0.0],
                    initial_size_min: 0.04,
                    initial_size_max: 0.09,
                    initial_rotation_min_deg: 0.0,
                    initial_rotation_max_deg: 0.0,
                    angular_velocity_min_deg: 0.0,
                    angular_velocity_max_deg: 0.0,
                    blend_mode: VfxBlendMode::Additive,
                    texture: None,
                    modules: vec![
                        VfxModuleSpec::Gravity {
                            acceleration: [0.0, 0.9, 0.0],
                        },
                        VfxModuleSpec::Turbulence {
                            strength: 2.4,
                            frequency: 1.6,
                            scroll_speed: 1.5,
                        },
                        VfxModuleSpec::ColorOverLifetime {
                            gradient: ColorGradient::default(),
                        },
                    ],
                },
            ],
        }
    }

    /// Starter 2D GPU fireflies/sparks effect designed for pixel-scale 2D scenes.
    #[must_use]
    pub fn starter_sparks_2d() -> Self {
        Self {
            schema_version: VFX_EFFECT_VERSION,
            name: "Fireflies 2D".to_owned(),
            space: VfxSpace::Mode2D,
            sim_space: VfxSimSpace::World,
            emitters: vec![VfxEmitterSpec {
                id: "fireflies".to_owned(),
                name: "Fireflies".to_owned(),
                enabled: true,
                capacity: 2048,
                spawn_rate: 60.0,
                burst_count: 24,
                burst_interval: 0.0,
                lifetime_min: 1.0,
                lifetime_max: 2.4,
                shape: VfxSpawnShape::Circle2D {
                    radius: 48.0,
                    edge_only: false,
                },
                initial_speed_min: 18.0,
                initial_speed_max: 64.0,
                initial_direction: [0.0, 1.0, 0.0],
                initial_size_min: 4.0,
                initial_size_max: 11.0,
                initial_rotation_min_deg: 0.0,
                initial_rotation_max_deg: 360.0,
                angular_velocity_min_deg: -90.0,
                angular_velocity_max_deg: 90.0,
                blend_mode: VfxBlendMode::Additive,
                texture: None,
                modules: vec![
                    VfxModuleSpec::Drag { coefficient: 0.6 },
                    VfxModuleSpec::Turbulence {
                        strength: 55.0,
                        frequency: 0.02,
                        scroll_speed: 1.2,
                    },
                    VfxModuleSpec::SizeOverLifetime {
                        curve: FloatCurve {
                            keys: vec![
                                FloatCurveKey {
                                    time: 0.0,
                                    value: 0.2,
                                },
                                FloatCurveKey {
                                    time: 0.25,
                                    value: 1.0,
                                },
                                FloatCurveKey {
                                    time: 1.0,
                                    value: 0.0,
                                },
                            ],
                        },
                    },
                    VfxModuleSpec::ColorOverLifetime {
                        gradient: ColorGradient {
                            stops: vec![
                                ColorGradientStop {
                                    time: 0.0,
                                    color: [0.65, 1.0, 0.85, 0.0],
                                },
                                ColorGradientStop {
                                    time: 0.2,
                                    color: [0.85, 1.0, 0.55, 1.0],
                                },
                                ColorGradientStop {
                                    time: 0.8,
                                    color: [1.0, 0.78, 0.25, 0.9],
                                },
                                ColorGradientStop {
                                    time: 1.0,
                                    color: [1.0, 0.5, 0.1, 0.0],
                                },
                            ],
                        },
                    },
                ],
            }],
        }
    }
}

impl Default for VfxEffectSpec {
    fn default() -> Self {
        Self::starter_sparks_3d()
    }
}

/// Validation diagnostic reported for an invalid [`VfxEffectSpec`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VfxValidationError {
    /// Emitter identifier that triggered the diagnostic, if scoped to an emitter.
    pub emitter_id: Option<String>,
    /// Zero-based module index inside the emitter, if scoped to a module.
    pub module_index: Option<usize>,
    /// Human-readable error description.
    pub message: String,
}

/// Parameters for [`METHOD_VFX_LOAD`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VfxLoadParams {
    /// Asset path relative to `assets/` ending with `.vfx.ron`.
    pub path: String,
}

/// Response returned by [`METHOD_VFX_LOAD`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VfxLoadResult {
    /// Normalized asset path relative to `assets/`.
    pub path: String,
    /// `true` if the file existed on disk; `false` when a starter template was returned.
    pub exists: bool,
    /// Loaded or starter effect specification.
    pub effect: VfxEffectSpec,
    /// Validation errors (empty if valid).
    pub errors: Vec<VfxValidationError>,
}

/// Parameters for [`METHOD_VFX_VALIDATE`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VfxValidateParams {
    /// Effect specification to validate.
    pub effect: VfxEffectSpec,
}

/// Response returned by [`METHOD_VFX_VALIDATE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VfxValidateResult {
    /// `true` when `errors` is empty.
    pub ok: bool,
    /// Validation diagnostics.
    pub errors: Vec<VfxValidationError>,
}

/// Parameters for [`METHOD_VFX_SAVE`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VfxSaveParams {
    /// Asset path relative to `assets/` ending with `.vfx.ron`.
    pub path: String,
    /// Effect specification to validate and write.
    pub effect: VfxEffectSpec,
}

/// Response returned by [`METHOD_VFX_SAVE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VfxSaveResult {
    /// `true` if validation succeeded and the file was written atomically.
    pub saved: bool,
    /// Normalized relative path under `assets/`.
    pub path: String,
    /// Validation errors preventing save, if any.
    pub errors: Vec<VfxValidationError>,
}

/// Parameters for [`METHOD_VFX_PREVIEW`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VfxPreviewParams {
    /// Effect specification to simulate deterministically.
    pub effect: VfxEffectSpec,
    /// Total simulated duration in seconds (clamped to `0.05..=5.0`).
    #[serde(default = "default_preview_duration")]
    pub duration_secs: f32,
    /// Fixed simulation step in seconds (clamped to `1/240..=1/15`).
    #[serde(default = "default_preview_dt")]
    pub dt_secs: f32,
    /// Deterministic PRNG seed.
    #[serde(default = "default_preview_seed")]
    pub seed: u32,
    /// Maximum particles included in the snapshot payload (clamped to `<= 2048`).
    #[serde(default = "default_preview_max_particles")]
    pub max_particles: usize,
}

const fn default_preview_duration() -> f32 {
    1.2
}

const fn default_preview_dt() -> f32 {
    1.0 / 60.0
}

const fn default_preview_seed() -> u32 {
    1337
}

const fn default_preview_max_particles() -> usize {
    512
}

/// Single particle sample returned by [`METHOD_VFX_PREVIEW`] for the editor canvas preview.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VfxPreviewParticle {
    /// Particle position `[x, y, z]`.
    pub position: [f32; 3],
    /// Particle velocity `[vx, vy, vz]`.
    pub velocity: [f32; 3],
    /// Linear/sRGB RGBA color `[r, g, b, a]`.
    pub color: [f32; 4],
    /// Effective billboard size.
    pub size: f32,
    /// Normalized age in `[0.0, 1.0]`.
    pub age_ratio: f32,
    /// Emitter index inside `VfxEffectSpec::emitters`.
    pub emitter_index: u32,
}

/// Deterministic preview snapshot returned by [`METHOD_VFX_PREVIEW`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VfxPreviewResult {
    /// `true` when validation succeeded and simulation ran.
    pub ok: bool,
    /// Validation errors if `ok == false`.
    pub errors: Vec<VfxValidationError>,
    /// Simulated elapsed time in seconds.
    pub simulated_secs: f32,
    /// Total live particles across all emitters at the end of simulation.
    pub alive_count: u32,
    /// Cumulative collision impacts counted during preview simulation.
    pub collision_hits: u32,
    /// Axis-aligned bounding box minimum `[x, y, z]`.
    pub bounds_min: [f32; 3],
    /// Axis-aligned bounding box maximum `[x, y, z]`.
    pub bounds_max: [f32; 3],
    /// Sampled live particles for UI canvas rendering.
    pub particles: Vec<VfxPreviewParticle>,
}

/// Live runtime telemetry returned by [`METHOD_VFX_STATS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct VfxStatsResult {
    /// Whether GPU particle simulation is enabled in `project.toml` (`[vfx].enabled`).
    pub vfx_enabled: bool,
    /// Whether 2D dynamic lighting & soft shadows are enabled in `project.toml` (`[vfx].lighting_2d`).
    pub lighting_2d_enabled: bool,
    /// Configured per-emitter capacity cap from `project.toml`.
    pub max_particles_per_emitter: u32,
    /// Configured 2D shadow raymarch step budget from `project.toml`.
    pub shadow_ray_steps: u32,
    /// Number of active `VfxEmitter` entities in the world.
    pub emitter_entity_count: u32,
    /// Number of GPU emitter buffers allocated across all active effects.
    pub gpu_emitter_count: u32,
    /// Total allocated GPU particle slots across all active emitters.
    pub allocated_gpu_particles: u32,
    /// Number of active 2D lights (`PointLight2d` + `SpotLight2d` + `DirectionalLight2d`).
    pub light_2d_count: u32,
    /// Number of active `ShadowCaster2d` entities.
    pub shadow_caster_2d_count: u32,
    /// Number of active `NormalMap2d` entities.
    pub normal_map_2d_count: u32,
}

/// Parameters for [`METHOD_VFX_BURST`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VfxBurstParams {
    /// Target entity GUID; if omitted, bursts all playing `VfxEmitter` entities.
    #[serde(default)]
    pub guid: Option<EntityGuid>,
    /// Optional explicit burst count override (if omitted, uses each emitter's `burst_count`).
    #[serde(default)]
    pub count: Option<u32>,
}

/// Response returned by [`METHOD_VFX_BURST`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VfxBurstResult {
    /// Number of emitter entities that queued a burst.
    pub triggered: u32,
}
