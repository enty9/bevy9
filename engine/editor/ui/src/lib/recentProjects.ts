import type { ProjectSummary } from "./tauriBridge";

export type RecentProject = Pick<ProjectSummary, "name" | "root_dir">;
const key = "bevy9.recent-projects.v1";
const limit = 12;

export function readRecentProjects(): RecentProject[] {
  try {
    const entries: unknown = JSON.parse(localStorage.getItem(key) ?? "[]");
    return Array.isArray(entries)
      ? entries.filter((p) => p && typeof p.name === "string" && typeof p.root_dir === "string").slice(0, limit)
      : [];
  } catch {
    return [];
  }
}

function write(entries: RecentProject[]) {
  try {
    localStorage.setItem(key, JSON.stringify(entries));
  } catch {
    // Storage may be disabled. Opening a project must still work.
  }
  return entries;
}

export function rememberProject({ name, root_dir }: RecentProject) {
  return write([{ name, root_dir }, ...readRecentProjects().filter((p) => p.root_dir !== root_dir)].slice(0, limit));
}

export function forgetProject(path: string) {
  return write(readRecentProjects().filter((p) => p.root_dir !== path));
}
