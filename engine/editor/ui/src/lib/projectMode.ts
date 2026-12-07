import type { WorldMode } from "../protocol/types.ts";

/** Normalizes a raw project default_mode string into a typed `WorldMode`, if valid. */
export function normalizeWorldMode(raw: string | null | undefined): WorldMode | null {
  if (!raw) {
    return null;
  }
  const normalized = raw.trim().toLowerCase();
  if (normalized === "2d" || normalized === "3d" || normalized === "hybrid") {
    return normalized;
  }
  return null;
}

/**
 * Resolves the effective project world mode from project metadata, falling back to
 * the Engine Host IPC welcome mode when running outside Tauri.
 */
export function resolveProjectWorldMode(
  projectDefaultMode: string | null | undefined,
  welcomeWorldMode: WorldMode | null | undefined,
): WorldMode | null {
  return normalizeWorldMode(projectDefaultMode) ?? normalizeWorldMode(welcomeWorldMode);
}

/**
 * Returns `true` only when the active project is a Hybrid project and therefore
 * exposes 2D/3D viewport dimension switching.
 */
export function canSwitchCameraDimension(
  projectDefaultMode: string | null | undefined,
  welcomeWorldMode: WorldMode | null | undefined,
): boolean {
  return resolveProjectWorldMode(projectDefaultMode, welcomeWorldMode) === "hybrid";
}

/** Resolves the active project display name shown in the top-left editor toolbar. */
export function resolveProjectDisplayName(
  activeProjectName: string | null | undefined,
  hostProjectName: string | null | undefined,
  welcomeProjectName: string | null | undefined,
): string {
  for (const candidate of [activeProjectName, hostProjectName, welcomeProjectName]) {
    const trimmed = candidate?.trim();
    if (trimmed) {
      return trimmed;
    }
  }
  return "No project loaded";
}
