import { normalizeAudioGraphPath } from "./audioGraphMeta.ts";
import { normalizeVfxPath } from "./vfxMeta.ts";
import { normalizeVisualScriptPath } from "./visualScriptMeta.ts";

export type CreatableObjectKind =
  | "model"
  | "vfx"
  | "audio_graph"
  | "visual_script"
  | "folder";

export interface CreatableObjectMeta {
  kind: CreatableObjectKind;
  title: string;
  submitLabel: string;
  defaultName: string;
  extension: string;
  defaultSubfolder: string;
  placeholder: string;
}

export const CREATABLE_OBJECT_META: Record<CreatableObjectKind, CreatableObjectMeta> = {
  model: {
    kind: "model",
    title: "New 3D Model (Blender)",
    submitLabel: "Create & Open in Blender",
    defaultName: "new_model",
    extension: ".glb",
    defaultSubfolder: "",
    placeholder: "e.g. hero_sword",
  },
  vfx: {
    kind: "vfx",
    title: "New VFX Particle Effect",
    submitLabel: "Create VFX Effect",
    defaultName: "new_effect",
    extension: ".vfx.ron",
    defaultSubfolder: "vfx",
    placeholder: "e.g. sparks",
  },
  audio_graph: {
    kind: "audio_graph",
    title: "New Audio DSP Graph",
    submitLabel: "Create Audio Graph",
    defaultName: "new_audio_graph",
    extension: ".agraph.ron",
    defaultSubfolder: "audio",
    placeholder: "e.g. ambient_synth",
  },
  visual_script: {
    kind: "visual_script",
    title: "New Visual Script",
    submitLabel: "Create Visual Script",
    defaultName: "new_script",
    extension: ".rhai",
    defaultSubfolder: "scripts",
    placeholder: "e.g. player_logic",
  },
  folder: {
    kind: "folder",
    title: "New Folder",
    submitLabel: "Create Folder",
    defaultName: "new_folder",
    extension: "",
    defaultSubfolder: "",
    placeholder: "e.g. characters/props",
  },
};

export type BuildAssetPathResult =
  | { ok: true; relativePath: string }
  | { ok: false; error: string };

/**
 * Validates user-entered object names and computes the normalized asset-relative path.
 */
export function buildCreatableObjectPath(
  kind: CreatableObjectKind,
  rawName: string,
  currentFolder: string,
): BuildAssetPathResult {
  const folder = currentFolder.trim().replace(/^\/+|\/+$/g, "");
  const trimmed = rawName.trim();
  if (!trimmed) {
    return { ok: false, error: "Enter a name." };
  }

  switch (kind) {
    case "model": {
      const base = trimmed.replace(/\.glb$/i, "").trim();
      if (
        !base ||
        base.startsWith(".") ||
        base.endsWith(".") ||
        /[\\/:*?"<>|]/.test(base)
      ) {
        return {
          ok: false,
          error: "Enter a valid model file name without path separators or invalid characters.",
        };
      }
      const relativePath = [folder, `${base}.glb`].filter(Boolean).join("/");
      return { ok: true, relativePath };
    }
    case "vfx": {
      const defaultFolder = folder || "vfx";
      const withExt = trimmed.toLowerCase().endsWith(".vfx.ron")
        ? trimmed
        : `${trimmed}.vfx.ron`;
      const combined = withExt.includes("/") ? withExt : `${defaultFolder}/${withExt}`;
      const normalized = normalizeVfxPath(combined);
      if (!normalized) {
        return {
          ok: false,
          error: "Enter a valid VFX effect name (e.g. sparks) without '..' or invalid characters.",
        };
      }
      return { ok: true, relativePath: normalized };
    }
    case "audio_graph": {
      const defaultFolder = folder || "audio";
      const normalized = normalizeAudioGraphPath(trimmed, defaultFolder);
      if (!normalized) {
        return {
          ok: false,
          error: "Enter a valid audio graph name (e.g. ambient_synth) without '..' or invalid characters.",
        };
      }
      return { ok: true, relativePath: normalized };
    }
    case "visual_script": {
      const defaultFolder = folder || "scripts";
      const normalized = normalizeVisualScriptPath(trimmed, defaultFolder);
      if (!normalized) {
        return {
          ok: false,
          error: "Enter a valid script name (e.g. player_logic) without '..' or invalid characters.",
        };
      }
      return { ok: true, relativePath: normalized };
    }
    case "folder": {
      const cleaned = trimmed.replace(/^\/+|\/+$/g, "");
      if (!cleaned) {
        return { ok: false, error: "Enter a valid folder name." };
      }
      const segments = cleaned.split("/").filter(Boolean);
      if (
        segments.length === 0 ||
        segments.some(
          (seg) =>
            seg === "." ||
            seg === ".." ||
            seg.startsWith(".") ||
            /[\\:*?"<>|]/.test(seg),
        )
      ) {
        return {
          ok: false,
          error: "Folder name cannot contain '..' or invalid characters.",
        };
      }
      const relativePath = [folder, segments.join("/")].filter(Boolean).join("/");
      return { ok: true, relativePath };
    }
  }
}
