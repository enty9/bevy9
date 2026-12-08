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
    /// GPU particle VFX and 2D dynamic lighting subsystem defaults.
    pub vfx: VfxSettings,
    /// Optional navigation surface loading and queries.
    pub navigation: NavigationSettings,
    /// Optional spatial streaming of additive `.level.ron` files.
    pub world_partition: WorldPartitionSettings,
    /// Optional Terrain heightfields and GPU-instanced Foliage subsystem (`[terrain]`).
    pub terrain: TerrainSettings,
    /// Optional client/server networking, replication, RPC, and prediction defaults (`[networking]`).
    pub networking: NetworkSettings,
}

/// Minimum allowed fixed network simulation tick rate (Hz) in `project.toml`.
pub const MIN_NET_TICK_RATE: u16 = 10;
/// Maximum allowed fixed network simulation tick rate (Hz) in `project.toml`.
pub const MAX_NET_TICK_RATE: u16 = 128;
/// Minimum allowed authoritative snapshot broadcast rate (Hz) in `project.toml`.
pub const MIN_NET_SNAPSHOT_RATE: u16 = 5;
/// Maximum allowed authoritative snapshot broadcast rate (Hz) in `project.toml`.
pub const MAX_NET_SNAPSHOT_RATE: u16 = 128;
/// Minimum allowed concurrent client cap in `project.toml`.
pub const MIN_NET_MAX_CLIENTS: u16 = 1;
/// Maximum allowed concurrent client cap in `project.toml`.
pub const MAX_NET_MAX_CLIENTS: u16 = 256;
/// Maximum allowed snapshot interpolation delay in milliseconds.
pub const MAX_NET_INTERPOLATION_DELAY_MS: u16 = 1_000;
/// Minimum allowed client input prediction history length in ticks.
pub const MIN_NET_PREDICTION_TICKS: u16 = 4;
/// Maximum allowed client input prediction history length in ticks.
pub const MAX_NET_PREDICTION_TICKS: u16 = 256;
/// Minimum allowed non-privileged default UDP port in `project.toml`.
pub const MIN_NET_DEFAULT_PORT: u16 = 1024;
/// Minimum allowed UDP datagram MTU payload bytes in `project.toml`.
pub const MIN_NET_MTU_BYTES: u16 = 512;
/// Maximum allowed UDP datagram MTU payload bytes in `project.toml`.
pub const MAX_NET_MTU_BYTES: u16 = 1_472;

/// Network replication, RPC, and client-side prediction defaults (`[networking]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkSettings {
    /// Enables the `engine_net` replication, RPC, and prediction subsystem.
    pub enabled: bool,
    /// Fixed network simulation tick rate in Hz (`10..=128`).
    pub tick_rate: u16,
    /// Authoritative snapshot broadcast rate in Hz (`5..=128`, `<= tick_rate`).
    pub snapshot_rate: u16,
    /// Maximum simultaneous connected clients (`1..=256`).
    pub max_clients: u16,
    /// Remote entity snapshot interpolation delay in milliseconds (`0..=1000`).
    pub interpolation_delay_ms: u16,
    /// Maximum unacknowledged client inputs kept for prediction/reconciliation (`4..=256`).
    pub max_prediction_ticks: u16,
    /// Default UDP listen/connect port (`1024..=65535`).
    pub default_port: u16,
    /// Maximum UDP datagram payload size in bytes (`512..=1472`).
    pub mtu_bytes: u16,
}

impl Default for NetworkSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            tick_rate: 60,
            snapshot_rate: 20,
            max_clients: 16,
            interpolation_delay_ms: 100,
            max_prediction_ticks: 64,
            default_port: 7777,
            mtu_bytes: 1_200,
        }
    }
}

impl NetworkSettings {
    /// Rejects networking parameters outside supported protocol and simulation bounds.
    pub fn validate(&self) -> Result<(), String> {
        if !(MIN_NET_TICK_RATE..=MAX_NET_TICK_RATE).contains(&self.tick_rate) {
            return Err(format!(
                "networking.tick_rate must be between {MIN_NET_TICK_RATE} and {MAX_NET_TICK_RATE}"
            ));
        }
        if !(MIN_NET_SNAPSHOT_RATE..=MAX_NET_SNAPSHOT_RATE).contains(&self.snapshot_rate)
            || self.snapshot_rate > self.tick_rate
        {
            return Err(format!(
                "networking.snapshot_rate must be between {MIN_NET_SNAPSHOT_RATE} and tick_rate ({})",
                self.tick_rate
            ));
        }
        if !(MIN_NET_MAX_CLIENTS..=MAX_NET_MAX_CLIENTS).contains(&self.max_clients) {
            return Err(format!(
                "networking.max_clients must be between {MIN_NET_MAX_CLIENTS} and {MAX_NET_MAX_CLIENTS}"
            ));
        }
        if self.interpolation_delay_ms > MAX_NET_INTERPOLATION_DELAY_MS {
            return Err(format!(
                "networking.interpolation_delay_ms must be <= {MAX_NET_INTERPOLATION_DELAY_MS}"
            ));
        }
        if !(MIN_NET_PREDICTION_TICKS..=MAX_NET_PREDICTION_TICKS)
            .contains(&self.max_prediction_ticks)
        {
            return Err(format!(
                "networking.max_prediction_ticks must be between {MIN_NET_PREDICTION_TICKS} and {MAX_NET_PREDICTION_TICKS}"
            ));
        }
        if self.default_port < MIN_NET_DEFAULT_PORT {
            return Err(format!(
                "networking.default_port must be >= {MIN_NET_DEFAULT_PORT}"
            ));
        }
        if !(MIN_NET_MTU_BYTES..=MAX_NET_MTU_BYTES).contains(&self.mtu_bytes) {
            return Err(format!(
                "networking.mtu_bytes must be between {MIN_NET_MTU_BYTES} and {MAX_NET_MTU_BYTES}"
            ));
        }
        Ok(())
    }
}

/// Minimum allowed instanced foliage budget per Foliage component in `project.toml`.
pub const MIN_FOLIAGE_MAX_INSTANCES: u32 = 64;
/// Maximum allowed instanced foliage budget per Foliage component in `project.toml`.
pub const MAX_FOLIAGE_MAX_INSTANCES: u32 = 200_000;

/// Terrain heightfield and GPU-instanced foliage defaults (`[terrain]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainSettings {
    /// Enables `.terrain.ron` heightfield meshing/physics and `.foliage.ron` GPU instancing.
    pub enabled: bool,
    /// Upper cap on active instances hydrated per Foliage component (`64..=200_000`).
    pub max_foliage_instances: u32,
}

impl Default for TerrainSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            max_foliage_instances: 32_768,
        }
    }
}

impl TerrainSettings {
    /// Rejects foliage instance budgets outside supported bounds.
    pub fn validate(&self) -> Result<(), String> {
        if !(MIN_FOLIAGE_MAX_INSTANCES..=MAX_FOLIAGE_MAX_INSTANCES)
            .contains(&self.max_foliage_instances)
        {
            return Err(format!(
                "terrain.max_foliage_instances must be between {MIN_FOLIAGE_MAX_INSTANCES} and {MAX_FOLIAGE_MAX_INSTANCES}"
            ));
        }
        Ok(())
    }
}

/// Existing projects only run streaming systems if explicitly enabled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorldPartitionSettings {
    /// Stream cells around authored `StreamingSource` entities during gameplay.
    pub enabled: bool,
}

/// Navigation is opt-in so existing games do not install navigation systems.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NavigationSettings {
    /// Load and bake `.nav.ron` surfaces referenced by scene entities.
    pub enabled: bool,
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

/// Minimum allowed per-emitter GPU particle capacity in `project.toml`.
pub const MIN_VFX_MAX_PARTICLES: u32 = 64;
/// Maximum allowed per-emitter GPU particle capacity in `project.toml`.
pub const MAX_VFX_MAX_PARTICLES: u32 = 1_048_576;
/// Minimum allowed 2D soft-shadow raymarch step count in `project.toml`.
pub const MIN_LIGHTING_2D_SHADOW_STEPS: u32 = 8;
/// Maximum allowed 2D soft-shadow raymarch step count in `project.toml`.
pub const MAX_LIGHTING_2D_SHADOW_STEPS: u32 = 256;

/// Project defaults for the Stage 10.1 GPU VFX and 2D lighting subsystem (`[vfx]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VfxSettings {
    /// Enables GPU compute particle simulation and rendering (`engine_vfx`).
    pub enabled: bool,
    /// Enables the 2D lighting, normal-map G-buffer, and soft 2D shadow pass on 2D cameras.
    pub lighting_2d: bool,
    /// Upper cap on GPU particle buffer capacity allocated per emitter (`64..=1_048_576`).
    pub max_particles_per_emitter: u32,
    /// Raymarch step budget for soft-penumbra 2D shadows (`8..=256`).
    pub shadow_ray_steps: u32,
}

impl Default for VfxSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            lighting_2d: false,
            max_particles_per_emitter: 65_536,
            shadow_ray_steps: 48,
        }
    }
}

impl VfxSettings {
    /// Rejects capacities or shadow step counts outside supported GPU bounds.
    pub fn validate(&self) -> Result<(), String> {
        if !(MIN_VFX_MAX_PARTICLES..=MAX_VFX_MAX_PARTICLES)
            .contains(&self.max_particles_per_emitter)
        {
            return Err(format!(
                "vfx.max_particles_per_emitter must be between {MIN_VFX_MAX_PARTICLES} and {MAX_VFX_MAX_PARTICLES}"
            ));
        }
        if !(MIN_LIGHTING_2D_SHADOW_STEPS..=MAX_LIGHTING_2D_SHADOW_STEPS)
            .contains(&self.shadow_ray_steps)
        {
            return Err(format!(
                "vfx.shadow_ray_steps must be between {MIN_LIGHTING_2D_SHADOW_STEPS} and {MAX_LIGHTING_2D_SHADOW_STEPS}"
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vfx_settings_default_and_validate() {
        let legacy: RuntimeDefaults = toml::from_str("").expect("empty defaults should parse");
        assert!(!legacy.vfx.enabled);
        assert!(!legacy.vfx.lighting_2d);
        assert_eq!(legacy.vfx.max_particles_per_emitter, 65_536);
        assert_eq!(legacy.vfx.shadow_ray_steps, 48);
        assert!(legacy.vfx.validate().is_ok());

        let parsed: RuntimeDefaults = toml::from_str(
            "[vfx]\nenabled = true\nlighting_2d = true\nmax_particles_per_emitter = 131072\nshadow_ray_steps = 64\n",
        )
        .expect("vfx table should parse");
        assert!(parsed.vfx.enabled);
        assert!(parsed.vfx.lighting_2d);
        assert_eq!(parsed.vfx.max_particles_per_emitter, 131_072);
        assert_eq!(parsed.vfx.shadow_ray_steps, 64);
        assert!(parsed.vfx.validate().is_ok());

        let invalid_cap = VfxSettings {
            max_particles_per_emitter: 8,
            ..Default::default()
        };
        assert!(invalid_cap.validate().is_err());

        let invalid_steps = VfxSettings {
            shadow_ray_steps: 512,
            ..Default::default()
        };
        assert!(invalid_steps.validate().is_err());
    }

    #[test]
    fn terrain_settings_default_and_validate() {
        let legacy: RuntimeDefaults = toml::from_str("").expect("empty defaults should parse");
        assert!(!legacy.terrain.enabled);
        assert_eq!(legacy.terrain.max_foliage_instances, 32_768);
        assert!(legacy.terrain.validate().is_ok());

        let parsed: RuntimeDefaults = toml::from_str(
            "[terrain]\nenabled = true\nmax_foliage_instances = 65536\n",
        )
        .expect("terrain table should parse");
        assert!(parsed.terrain.enabled);
        assert_eq!(parsed.terrain.max_foliage_instances, 65_536);
        assert!(parsed.terrain.validate().is_ok());

        assert!(TerrainSettings {
            enabled: true,
            max_foliage_instances: 8,
        }
        .validate()
        .is_err());
        assert!(TerrainSettings {
            enabled: true,
            max_foliage_instances: 500_000,
        }
        .validate()
        .is_err());
    }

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

    #[test]
    fn network_settings_default_and_validate() {
        let legacy: RuntimeDefaults = toml::from_str("").expect("empty defaults should parse");
        assert!(!legacy.networking.enabled);
        assert_eq!(legacy.networking.tick_rate, 60);
        assert_eq!(legacy.networking.snapshot_rate, 20);
        assert_eq!(legacy.networking.max_clients, 16);
        assert_eq!(legacy.networking.interpolation_delay_ms, 100);
        assert_eq!(legacy.networking.max_prediction_ticks, 64);
        assert_eq!(legacy.networking.default_port, 7777);
        assert_eq!(legacy.networking.mtu_bytes, 1_200);
        assert!(legacy.networking.validate().is_ok());

        let parsed: RuntimeDefaults = toml::from_str(
            "[networking]\nenabled = true\ntick_rate = 64\nsnapshot_rate = 32\nmax_clients = 32\ninterpolation_delay_ms = 80\nmax_prediction_ticks = 96\ndefault_port = 9001\nmtu_bytes = 1350\n",
        )
        .expect("networking table should parse");
        assert!(parsed.networking.enabled);
        assert_eq!(parsed.networking.tick_rate, 64);
        assert_eq!(parsed.networking.snapshot_rate, 32);
        assert_eq!(parsed.networking.max_clients, 32);
        assert!(parsed.networking.validate().is_ok());

        for bad in [
            NetworkSettings { tick_rate: 5, ..Default::default() },
            NetworkSettings { tick_rate: 30, snapshot_rate: 60, ..Default::default() },
            NetworkSettings { max_clients: 0, ..Default::default() },
            NetworkSettings { interpolation_delay_ms: 2000, ..Default::default() },
            NetworkSettings { max_prediction_ticks: 2, ..Default::default() },
            NetworkSettings { default_port: 80, ..Default::default() },
            NetworkSettings { mtu_bytes: 256, ..Default::default() },
        ] {
            assert!(bad.validate().is_err(), "expected invalid: {bad:?}");
        }
    }
}
