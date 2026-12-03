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

export interface ProjectSettings {
  project: { default_mode: WorldMode; startup_scene: string; input_mapping?: string };
  render: { profile: RenderProfile };
  physics: { memberships: number; filter: number };
  audio: AudioProjectSettings;
}

export function loadProjectSettings(root: string): Promise<ProjectSettings> {
  return invoke("load_project_settings", { root });
}

export function saveProjectSettings(root: string, expected: ProjectSettings, next: ProjectSettings): Promise<void> {
  return invoke("save_project_settings", { root, expected, next });
}
