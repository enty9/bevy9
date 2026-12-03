//! Project-wide runtime defaults in `project.toml`. Kept free of Bevy dependencies
//! so the desktop shell edits the same schema as the engine without linking it.

use serde::{Deserialize, Serialize};

/// Optional top-level manifest sections. Missing sections preserve engine defaults.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RuntimeDefaults {
    /// Rendering quality for game and editor views.
    pub render: RenderSettings,
    /// Collision masks for colliders without explicit layers.
    pub physics: PhysicsSettings,
    /// Initial mixer controls (live controls may override them).
    pub audio: AudioSettings,
}

/// Rendering configuration.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RenderSettings {
    /// Camera effects and shadow-map quality preset.
    pub profile: RenderProfile,
}

/// Rendering quality / GPU cost trade-off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenderProfile {
    /// Small shadow maps and minimal post-processing.
    #[serde(alias = "performance")]
    Low,
    /// Standard shadows and spatial anti-aliasing.
    #[default]
    #[serde(alias = "balanced")]
    Medium,
    /// Temporal anti-aliasing, ambient occlusion and bloom.
    #[serde(alias = "quality")]
    High,
    /// Adds screen-space reflections and volumetric effects.
    Ultra,
}

impl RenderProfile {
    /// Directional and point-light shadow map resolutions for this preset.
    pub const fn shadow_map_sizes(self) -> (usize, usize) {
        match self {
            Self::Low => (1024, 512),
            Self::Medium => (2048, 1024),
            Self::High | Self::Ultra => (4096, 2048),
        }
    }
}

/// Defaults correspond to Rapier's 32-bit membership and filter masks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PhysicsSettings {
    /// Layer bits a collider belongs to.
    pub memberships: u32,
    /// Layer bits it accepts for collisions.
    pub filter: u32,
}

impl Default for PhysicsSettings {
    fn default() -> Self {
        Self {
            memberships: u32::MAX,
            filter: u32::MAX,
        }
    }
}

/// Initial settings of one mixer bus.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BusDefaults {
    /// Linear gain from 0 to 1.
    pub gain: f32,
    /// Low-pass cutoff from 20 to 20000 Hz.
    pub low_pass_hz: f32,
    /// Reverb send from 0 to 1.
    pub reverb: f32,
}

impl Default for BusDefaults {
    fn default() -> Self {
        Self {
            gain: 1.,
            low_pass_hz: 20_000.,
            reverb: 0.,
        }
    }
}

/// Audio mixer backend selected in `project.toml`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioBackendKind {
    /// Classic Kira mixer backend (default).
    #[default]
    Kira,
    /// Modular Firewheel DSP audio graph backend.
    Firewheel,
}

/// Project defaults for the audio backend and each supported bus.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSettings {
    /// Active audio backend implementation (`kira` or `firewheel`).
    #[serde(default)]
    pub backend: AudioBackendKind,
    /// Overall output.
    pub master: BusDefaults,
    /// Sound effects.
    pub sfx: BusDefaults,
    /// Background music.
    pub music: BusDefaults,
    /// UI sounds.
    pub ui: BusDefaults,
    /// Voice/dialog.
    pub voice: BusDefaults,
}

impl AudioSettings {
    /// Rejects values outside the mixer limits (including infinities and NaNs).
    pub fn validate(&self) -> Result<(), String> {
        for (name, bus) in [
            ("master", self.master),
            ("sfx", self.sfx),
            ("music", self.music),
            ("ui", self.ui),
            ("voice", self.voice),
        ] {
            if !(0.0..=1.0).contains(&bus.gain)
                || !(0.0..=1.0).contains(&bus.reverb)
                || !(20.0..=20_000.0).contains(&bus.low_pass_hz)
            {
                return Err(format!("audio.{name}: gain and reverb must be 0–1; low-pass cutoff must be 20–20000 Hz"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_backend_defaults_to_kira_and_roundtrips_json() {
        let legacy: AudioSettings = serde_json::from_str("{}").expect("legacy json should parse");
        assert_eq!(legacy.backend, AudioBackendKind::Kira);
        assert!(legacy.validate().is_ok());

        let fw: AudioSettings =
            serde_json::from_str(r#"{"backend":"firewheel"}"#).expect("firewheel json should parse");
        assert_eq!(fw.backend, AudioBackendKind::Firewheel);
        assert_eq!(
            serde_json::to_string(&AudioBackendKind::Kira).unwrap(),
            "\"kira\""
        );
        assert_eq!(
            serde_json::to_string(&AudioBackendKind::Firewheel).unwrap(),
            "\"firewheel\""
        );

        let legacy_toml: RuntimeDefaults =
            toml::from_str("[audio.music]\ngain = 0.5\n").expect("legacy toml should parse");
        assert_eq!(legacy_toml.audio.backend, AudioBackendKind::Kira);
        assert_eq!(legacy_toml.audio.music.gain, 0.5);

        let fw_toml: RuntimeDefaults =
            toml::from_str("[audio]\nbackend = \"firewheel\"\n").expect("fw toml should parse");
        assert_eq!(fw_toml.audio.backend, AudioBackendKind::Firewheel);
    }
}
