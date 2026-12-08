import { invoke } from "@tauri-apps/api/core";
import type { WorldMode } from "../protocol/types";

export const audioBuses = ["master", "sfx", "music", "ui", "voice"] as const;
export type Bus = (typeof audioBuses)[number];
export type BusSettings = { gain: number; low_pass_hz: number; reverb: number };
export const audioBackends = ["kira", "firewheel"] as const;
export type AudioBackendKind = (typeof audioBackends)[number];
export const audioBackendLabel = (backend: AudioBackendKind) =>
  backend === "firewheel" ? "Firewheel" : "Kira";
export const renderProfiles = ["low", "medium", "high", "ultra"] as const;
export type RenderProfile = (typeof renderProfiles)[number];
export const renderProfileLabel = (profile: RenderProfile) => profile[0]!.toUpperCase() + profile.slice(1);

export type AudioProjectSettings = Record<Bus, BusSettings> & {
  backend?: AudioBackendKind;
};

export interface VfxProjectSettings {
  enabled: boolean;
  lighting_2d: boolean;
  max_particles_per_emitter: number;
  shadow_ray_steps: number;
}

export const DEFAULT_VFX_PROJECT_SETTINGS: VfxProjectSettings = {
  enabled: false,
  lighting_2d: false,
  max_particles_per_emitter: 65536,
  shadow_ray_steps: 48,
};

export interface TerrainProjectSettings {
  enabled: boolean;
  max_foliage_instances: number;
}

export const DEFAULT_TERRAIN_PROJECT_SETTINGS: TerrainProjectSettings = {
  enabled: false,
  max_foliage_instances: 32768,
};

export interface NetworkProjectSettings {
  enabled: boolean;
  tick_rate: number;
  snapshot_rate: number;
  max_clients: number;
  interpolation_delay_ms: number;
  max_prediction_ticks: number;
  default_port: number;
  mtu_bytes: number;
}

export const DEFAULT_NETWORK_PROJECT_SETTINGS: NetworkProjectSettings = {
  enabled: false,
  tick_rate: 60,
  snapshot_rate: 20,
  max_clients: 16,
  interpolation_delay_ms: 100,
  max_prediction_ticks: 64,
  default_port: 7777,
  mtu_bytes: 1200,
};

export interface ProjectSettings {
  project: { default_mode: WorldMode; startup_scene: string; input_mapping?: string };
  render: { profile: RenderProfile };
  physics: { memberships: number; filter: number };
  audio: AudioProjectSettings;
  vfx?: VfxProjectSettings;
  navigation?: { enabled: boolean };
  world_partition?: { enabled: boolean };
  terrain?: TerrainProjectSettings;
  networking?: NetworkProjectSettings;
}

export function loadProjectSettings(root: string): Promise<ProjectSettings> {
  return invoke("load_project_settings", { root });
}

export function saveProjectSettings(root: string, expected: ProjectSettings, next: ProjectSettings): Promise<void> {
  return invoke("save_project_settings", { root, expected, next });
}
