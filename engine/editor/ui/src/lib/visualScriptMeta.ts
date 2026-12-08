/**
 * Normalizes a user-provided script file name into a safe assets-relative `.rhai` path.
 * Returns `null` if invalid or attempting path traversal.
 */
export function normalizeVisualScriptPath(
  rawName: string,
  folder = "",
): string | null {
  const cleaned = rawName.trim().replace(/\\/g, "/").replace(/^\/+|\/+$/g, "");
  if (!cleaned) {
    return null;
  }
  const withExt = cleaned.toLowerCase().endsWith(".rhai")
    ? cleaned
    : `${cleaned}.rhai`;
  const cleanFolder = folder.trim().replace(/\\/g, "/").replace(/^\/+|\/+$/g, "");
  const combined =
    withExt.includes("/") || !cleanFolder
      ? withExt
      : `${cleanFolder}/${withExt}`;
  const segments = combined.split("/");
  for (const seg of segments) {
    if (
      !seg ||
      seg === "." ||
      seg === ".." ||
      seg.startsWith(".") ||
      /[\\:*?"<>|]/.test(seg)
    ) {
      return null;
    }
  }
  return combined;
}
