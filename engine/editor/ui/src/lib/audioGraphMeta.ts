export const AUDIO_GRAPH_SUFFIX = ".agraph.ron";

const VALID_PARAM_RE = /^[A-Za-z_][A-Za-z0-9_]*$/;

/** Returns `true` when `path` ends with the `.agraph.ron` audio DSP graph extension. */
export function isAudioGraphPath(path: string): boolean {
  return path.trim().toLowerCase().endsWith(AUDIO_GRAPH_SUFFIX);
}

/** Validates an audio DSP parameter identifier (`[A-Za-z_][A-Za-z0-9_]*`). */
export function isValidAudioParamName(name: string): boolean {
  return VALID_PARAM_RE.test(name);
}

/**
 * Normalizes a user-provided audio graph name into a safe assets-relative `.agraph.ron` path
 * (defaulting to `audio/<name>.agraph.ron`). Returns `null` if invalid or attempting path traversal.
 */
export function normalizeAudioGraphPath(
  rawName: string,
  folder = "audio",
): string | null {
  const cleaned = rawName.trim().replace(/\\/g, "/").replace(/^\/+|\/+$/g, "");
  if (!cleaned) {
    return null;
  }
  const withExt = cleaned.toLowerCase().endsWith(AUDIO_GRAPH_SUFFIX)
    ? cleaned
    : `${cleaned}${AUDIO_GRAPH_SUFFIX}`;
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
  const last = segments[segments.length - 1];
  const stem = last.slice(0, last.length - AUDIO_GRAPH_SUFFIX.length);
  if (!stem || stem.startsWith(".") || stem.endsWith(".")) {
    return null;
  }
  return combined;
}
