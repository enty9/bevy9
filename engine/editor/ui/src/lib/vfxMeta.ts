export const VFX_FILE_SUFFIX = ".vfx.ron";

/** Returns `true` when `path` ends with the `.vfx.ron` GPU particle effect extension. */
export function isVfxPath(path: string): boolean {
  return path.trim().toLowerCase().endsWith(VFX_FILE_SUFFIX);
}

/** Normalizes a `.vfx.ron` asset-relative path and rejects path traversal or invalid characters. */
export function normalizeVfxPath(raw: string): string | null {
  const cleaned = raw.trim().replace(/\\/g, "/");
  if (
    !cleaned ||
    cleaned.startsWith("/") ||
    cleaned.includes(":") ||
    cleaned.includes("#")
  ) {
    return null;
  }
  const parts = cleaned.split("/").filter((seg) => seg.length > 0 && seg !== ".");
  if (parts.length === 0) {
    return null;
  }
  for (const part of parts) {
    if (part === ".." || part.startsWith(".")) {
      return null;
    }
  }
  const joined = parts.join("/");
  if (
    !joined.toLowerCase().endsWith(VFX_FILE_SUFFIX) ||
    joined.length <= VFX_FILE_SUFFIX.length
  ) {
    return null;
  }
  return joined;
}
