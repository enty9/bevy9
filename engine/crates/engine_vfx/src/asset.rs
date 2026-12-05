//! `.vfx.ron` asset loading, serialization, path normalization, and semantic validation.

use std::{
    collections::HashSet,
    path::{Component, Path},
};

use bevy_asset::{io::Reader, Asset, AssetLoader, LoadContext};
use bevy_reflect::TypePath;
use engine_project_settings::{MAX_VFX_MAX_PARTICLES, MIN_VFX_MAX_PARTICLES};
use engine_protocol::{
    VfxEffectSpec, VfxModuleSpec, VfxSpawnShape, VfxValidationError, VFX_EFFECT_VERSION,
    VFX_FILE_SUFFIX,
};
use ron::ser::PrettyConfig;
use thiserror::Error;

/// Errors raised while loading, deserializing, or serializing a `.vfx.ron` effect asset.
#[derive(Debug, Error)]
pub enum VfxAssetError {
    /// Underlying asset reader I/O failure.
    #[error("failed to read VFX asset: {0}")]
    Io(#[from] std::io::Error),
    /// RON parsing failure.
    #[error("failed to parse .vfx.ron: {0}")]
    RonDe(#[from] ron::error::SpannedError),
    /// RON serialization failure.
    #[error("failed to serialize .vfx.ron: {0}")]
    RonSer(#[from] ron::Error),
    /// Semantic validation failure on load.
    #[error("invalid VFX effect asset: {0}")]
    Validation(String),
}

/// Bevy [`Asset`] wrapping a validated [`VfxEffectSpec`] loaded from a `.vfx.ron` file.
#[derive(Asset, TypePath, Debug, Clone, PartialEq)]
pub struct VfxEffectAsset {
    /// Deserialized particle effect specification.
    pub spec: VfxEffectSpec,
}

/// Bevy [`AssetLoader`] for `.vfx.ron` particle effect assets.
#[derive(Default, TypePath)]
pub struct VfxEffectAssetLoader;

impl AssetLoader for VfxEffectAssetLoader {
    type Asset = VfxEffectAsset;
    type Settings = ();
    type Error = VfxAssetError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        _load_context: &mut LoadContext<'_>,
    ) -> Result<Self::Asset, Self::Error> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        let text = std::str::from_utf8(&bytes)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        let spec = deserialize_vfx_ron(text)?;
        let errors = validate_vfx_effect(&spec);
        if let Some(first) = errors.first() {
            return Err(VfxAssetError::Validation(first.message.clone()));
        }
        Ok(VfxEffectAsset { spec })
    }

    fn extensions(&self) -> &[&str] {
        &["vfx.ron"]
    }
}

/// Validates and normalizes a relative `.vfx.ron` asset path using `/` separators.
///
/// Rejects empty paths, absolute paths, `..` traversal, Windows drive prefixes, `:`, `#`,
/// or missing `.vfx.ron` suffix.
#[must_use]
pub fn normalize_vfx_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim().replace('\\', "/");
    if trimmed.is_empty()
        || trimmed.starts_with('/')
        || trimmed.contains(':')
        || trimmed.contains('#')
    {
        return None;
    }

    let mut parts = Vec::new();
    for component in Path::new(&trimmed).components() {
        match component {
            Component::Normal(seg) => {
                let s = seg.to_str()?;
                if s.is_empty() || s.starts_with('.') {
                    return None;
                }
                parts.push(s);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }

    let joined = parts.join("/");
    if !joined.to_ascii_lowercase().ends_with(VFX_FILE_SUFFIX)
        || joined.len() <= VFX_FILE_SUFFIX.len()
    {
        return None;
    }
    Some(joined)
}

/// Serializes a [`VfxEffectSpec`] into human-readable pretty RON.
pub fn serialize_vfx_ron(spec: &VfxEffectSpec) -> Result<String, VfxAssetError> {
    Ok(ron::ser::to_string_pretty(spec, PrettyConfig::default())?)
}

/// Deserializes a [`VfxEffectSpec`] from RON text.
pub fn deserialize_vfx_ron(raw: &str) -> Result<VfxEffectSpec, VfxAssetError> {
    Ok(ron::de::from_str(raw)?)
}

/// Performs comprehensive semantic validation of a [`VfxEffectSpec`].
#[must_use]
pub fn validate_vfx_effect(spec: &VfxEffectSpec) -> Vec<VfxValidationError> {
    let mut errors = Vec::new();
    let push_global = |errors: &mut Vec<VfxValidationError>, msg: String| {
        errors.push(VfxValidationError {
            emitter_id: None,
            module_index: None,
            message: msg,
        });
    };

    if spec.schema_version != VFX_EFFECT_VERSION {
        push_global(
            &mut errors,
            format!(
                "unsupported schema_version {} (expected {VFX_EFFECT_VERSION})",
                spec.schema_version
            ),
        );
    }

    if spec.name.trim().is_empty() {
        push_global(&mut errors, "effect name must not be empty".to_owned());
    }

    if spec.emitters.is_empty() {
        push_global(
            &mut errors,
            "effect must contain at least one emitter".to_owned(),
        );
    }

    let mut seen_ids = HashSet::new();
    for emitter in &spec.emitters {
        let eid = Some(emitter.id.clone());
        let push_em = |errors: &mut Vec<VfxValidationError>, msg: String| {
            errors.push(VfxValidationError {
                emitter_id: eid.clone(),
                module_index: None,
                message: msg,
            });
        };

        if emitter.id.trim().is_empty() {
            push_em(&mut errors, "emitter id must not be empty".to_owned());
        } else if !seen_ids.insert(emitter.id.clone()) {
            push_em(
                &mut errors,
                format!("duplicate emitter id '{}'", emitter.id),
            );
        }

        if emitter.name.trim().is_empty() {
            push_em(&mut errors, "emitter name must not be empty".to_owned());
        }

        if !(MIN_VFX_MAX_PARTICLES..=MAX_VFX_MAX_PARTICLES).contains(&emitter.capacity) {
            push_em(
                &mut errors,
                format!(
                    "emitter capacity {} must be between {MIN_VFX_MAX_PARTICLES} and {MAX_VFX_MAX_PARTICLES}",
                    emitter.capacity
                ),
            );
        }

        if !emitter.spawn_rate.is_finite() || emitter.spawn_rate < 0.0 {
            push_em(&mut errors, "spawn_rate must be finite and >= 0".to_owned());
        }

        if !emitter.burst_interval.is_finite() || emitter.burst_interval < 0.0 {
            push_em(
                &mut errors,
                "burst_interval must be finite and >= 0".to_owned(),
            );
        }

        if !emitter.lifetime_min.is_finite()
            || !emitter.lifetime_max.is_finite()
            || emitter.lifetime_min <= 0.0
            || emitter.lifetime_max < emitter.lifetime_min
        {
            push_em(
                &mut errors,
                "lifetime_min must be > 0 and <= lifetime_max".to_owned(),
            );
        }

        if !emitter.initial_speed_min.is_finite()
            || !emitter.initial_speed_max.is_finite()
            || emitter.initial_speed_max < emitter.initial_speed_min
        {
            push_em(
                &mut errors,
                "initial_speed_min must be finite and <= initial_speed_max".to_owned(),
            );
        }

        if !emitter.initial_size_min.is_finite()
            || !emitter.initial_size_max.is_finite()
            || emitter.initial_size_min <= 0.0
            || emitter.initial_size_max < emitter.initial_size_min
        {
            push_em(
                &mut errors,
                "initial_size_min must be > 0 and <= initial_size_max".to_owned(),
            );
        }

        if !emitter.initial_direction.iter().all(|v| v.is_finite()) {
            push_em(
                &mut errors,
                "initial_direction components must be finite".to_owned(),
            );
        }

        match &emitter.shape {
            VfxSpawnShape::Point => {}
            VfxSpawnShape::Sphere { radius, .. } => {
                if !radius.is_finite() || *radius < 0.0 {
                    push_em(&mut errors, "sphere radius must be finite and >= 0".into());
                }
            }
            VfxSpawnShape::Box { half_extents } => {
                if !half_extents.iter().all(|v| v.is_finite() && *v >= 0.0) {
                    push_em(
                        &mut errors,
                        "box half_extents must be finite and >= 0".into(),
                    );
                }
            }
            VfxSpawnShape::Cone { angle_deg, radius } => {
                if !angle_deg.is_finite() || !(0.0..=89.5).contains(angle_deg) {
                    push_em(&mut errors, "cone angle_deg must be within 0..=89.5".into());
                }
                if !radius.is_finite() || *radius < 0.0 {
                    push_em(&mut errors, "cone radius must be finite and >= 0".into());
                }
            }
            VfxSpawnShape::Circle2D { radius, .. } => {
                if !radius.is_finite() || *radius < 0.0 {
                    push_em(&mut errors, "circle2d radius must be finite and >= 0".into());
                }
            }
        }

        for (idx, module) in emitter.modules.iter().enumerate() {
            let push_mod = |errors: &mut Vec<VfxValidationError>, msg: String| {
                errors.push(VfxValidationError {
                    emitter_id: eid.clone(),
                    module_index: Some(idx),
                    message: msg,
                });
            };
            match module {
                VfxModuleSpec::Gravity { acceleration } => {
                    if !acceleration.iter().all(|v| v.is_finite()) {
                        push_mod(&mut errors, "gravity acceleration must be finite".into());
                    }
                }
                VfxModuleSpec::Drag { coefficient } => {
                    if !coefficient.is_finite() || *coefficient < 0.0 {
                        push_mod(
                            &mut errors,
                            "drag coefficient must be finite and >= 0".into(),
                        );
                    }
                }
                VfxModuleSpec::Turbulence {
                    strength,
                    frequency,
                    scroll_speed,
                } => {
                    if !strength.is_finite()
                        || !frequency.is_finite()
                        || !scroll_speed.is_finite()
                        || *frequency < 0.0
                    {
                        push_mod(
                            &mut errors,
                            "turbulence parameters must be finite with frequency >= 0".into(),
                        );
                    }
                }
                VfxModuleSpec::Vortex {
                    axis,
                    strength,
                    pull,
                } => {
                    let len_sq = axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2];
                    if !axis.iter().all(|v| v.is_finite()) || len_sq <= 1e-8 {
                        push_mod(&mut errors, "vortex axis must be finite and non-zero".into());
                    }
                    if !strength.is_finite() || !pull.is_finite() {
                        push_mod(&mut errors, "vortex strength and pull must be finite".into());
                    }
                }
                VfxModuleSpec::SizeOverLifetime { curve }
                | VfxModuleSpec::VelocityOverLifetime { curve } => {
                    if curve.keys.is_empty() {
                        push_mod(&mut errors, "curve must contain at least one key".into());
                    }
                    for key in &curve.keys {
                        if !key.time.is_finite()
                            || !(0.0..=1.0).contains(&key.time)
                            || !key.value.is_finite()
                            || key.value < 0.0
                        {
                            push_mod(
                                &mut errors,
                                "curve keys must have time in 0..=1 and finite value >= 0".into(),
                            );
                            break;
                        }
                    }
                }
                VfxModuleSpec::ColorOverLifetime { gradient } => {
                    if gradient.stops.is_empty() {
                        push_mod(
                            &mut errors,
                            "color gradient must contain at least one stop".into(),
                        );
                    }
                    for stop in &gradient.stops {
                        if !stop.time.is_finite()
                            || !(0.0..=1.0).contains(&stop.time)
                            || !stop.color.iter().all(|c| c.is_finite() && *c >= 0.0)
                        {
                            push_mod(
                                &mut errors,
                                "color gradient stops must have time in 0..=1 and finite channels >= 0".into(),
                            );
                            break;
                        }
                    }
                }
                VfxModuleSpec::Collision {
                    planes,
                    restitution,
                    friction,
                    ..
                } => {
                    if !restitution.is_finite() || !(0.0..=1.5).contains(restitution) {
                        push_mod(&mut errors, "restitution must be within 0.0..=1.5".into());
                    }
                    if !friction.is_finite() || !(0.0..=1.0).contains(friction) {
                        push_mod(&mut errors, "friction must be within 0.0..=1.0".into());
                    }
                    for plane in planes {
                        let n = plane.normal;
                        let len_sq = n[0] * n[0] + n[1] * n[1] + n[2] * n[2];
                        if !plane.origin.iter().all(|v| v.is_finite())
                            || !n.iter().all(|v| v.is_finite())
                            || len_sq <= 1e-8
                        {
                            push_mod(
                                &mut errors,
                                "collision plane must have finite origin and non-zero normal"
                                    .into(),
                            );
                            break;
                        }
                    }
                }
            }
        }
    }

    errors
}
