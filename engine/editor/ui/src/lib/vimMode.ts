import type { EntityPresetKind, GizmoMode, ViewportCameraMode } from "../protocol/types.ts";

export type VimMode = "normal" | "fly" | "command";

export type EditorPanelId =
  | "outliner"
  | "viewport"
  | "inspector"
  | "content"
  | "console"
  | "profiler";

export type ParsedVimCommand =
  | { kind: "create_model"; name?: string }
  | { kind: "create_vfx"; name?: string }
  | { kind: "create_audio"; name?: string }
  | { kind: "create_script"; name?: string }
  | { kind: "create_folder"; name?: string }
  | { kind: "create_tilemap" }
  | { kind: "spawn_preset"; preset: EntityPresetKind; name?: string }
  | { kind: "rename_entity"; name?: string }
  | { kind: "delete_selected" }
  | { kind: "toggle_visibility" }
  | { kind: "focus_camera" }
  | { kind: "enter_fly" }
  | { kind: "save_scene" }
  | { kind: "save_scene_as" }
  | { kind: "undo" }
  | { kind: "redo" }
  | { kind: "pie_play" }
  | { kind: "pie_pause" }
  | { kind: "pie_stop" }
  | { kind: "pie_step" }
  | { kind: "camera_mode"; mode: ViewportCameraMode }
  | { kind: "gizmo_mode"; mode: GizmoMode }
  | { kind: "toggle_gizmo_space" }
  | { kind: "toggle_gizmo_snap" }
  | { kind: "toggle_colliders" }
  | { kind: "focus_panel"; panel: EditorPanelId }
  | { kind: "toggle_zen" }
  | { kind: "tab_viewport" }
  | { kind: "tab_next" }
  | { kind: "tab_prev" }
  | { kind: "tab_close" }
  | { kind: "open_add_menu" }
  | { kind: "open_help" }
  | { kind: "unknown"; raw: string };

export interface VimCommandSpec {
  id: string;
  command: string;
  aliases: string[];
  label: string;
  category: "Create" | "Scene" | "Camera" | "Panel" | "Edit" | "Play";
  usage?: string;
  shortcut?: string;
  description: string;
  runCommand: string;
}

export interface LeaderChordOption {
  key: string;
  label: string;
  group?: boolean;
  command?: ParsedVimCommand;
  children?: LeaderChordOption[];
}

export const VIM_COMMAND_CATALOG: VimCommandSpec[] = [
  {
    id: "create_model",
    command: "model",
    aliases: ["new-model", "blender", "glb"],
    label: "New 3D Model (Blender)",
    category: "Create",
    usage: ":model [name]",
    shortcut: "Space c m",
    description: "Create a new .glb 3D model and open it in Blender",
    runCommand: "model",
  },
  {
    id: "create_vfx",
    command: "vfx",
    aliases: ["new-vfx", "particles"],
    label: "New VFX Particle Effect",
    category: "Create",
    usage: ":vfx [name]",
    shortcut: "Space c v",
    description: "Create a new GPU VFX effect (.vfx.ron)",
    runCommand: "vfx",
  },
  {
    id: "create_audio",
    command: "audio",
    aliases: ["new-audio", "agraph", "sound", "dsp"],
    label: "New Audio DSP Graph",
    category: "Create",
    usage: ":audio [name]",
    shortcut: "Space c a",
    description: "Create a new Firewheel audio DSP graph (.agraph.ron)",
    runCommand: "audio",
  },
  {
    id: "create_script",
    command: "script",
    aliases: ["new-script", "vscript", "rhai"],
    label: "New Visual Script",
    category: "Create",
    usage: ":script [name]",
    shortcut: "Space c s",
    description: "Create a new visual script graph (.rhai)",
    runCommand: "script",
  },
  {
    id: "create_tilemap",
    command: "tilemap",
    aliases: ["new-tilemap"],
    label: "New Tilemap",
    category: "Create",
    usage: ":tilemap",
    shortcut: "Space c t",
    description: "Create a new 2D tilemap asset",
    runCommand: "tilemap",
  },
  {
    id: "create_folder",
    command: "mkdir",
    aliases: ["folder", "new-folder"],
    label: "New Content Folder",
    category: "Create",
    usage: ":mkdir [name]",
    shortcut: "Space c f",
    description: "Create a new folder in Content Browser",
    runCommand: "mkdir",
  },
  {
    id: "spawn_empty",
    command: "spawn empty",
    aliases: ["add", "entity"],
    label: "Spawn Empty Entity",
    category: "Create",
    usage: ":spawn <preset> [name]",
    shortcut: "Space c e",
    description: "Spawn an entity preset in the active scene",
    runCommand: "spawn empty",
  },
  {
    id: "spawn_point_light",
    command: "spawn point_light",
    aliases: ["light", "point-light"],
    label: "Spawn Point Light",
    category: "Create",
    usage: ":spawn point_light [name]",
    shortcut: "Space c l",
    description: "Spawn a 3D Point Light in the scene",
    runCommand: "spawn point_light",
  },
  {
    id: "spawn_dir_light",
    command: "spawn directional_light",
    aliases: ["sun", "dir-light"],
    label: "Spawn Directional Light",
    category: "Create",
    usage: ":spawn directional_light [name]",
    shortcut: "Space c d",
    description: "Spawn a 3D Directional Light in the scene",
    runCommand: "spawn directional_light",
  },
  {
    id: "spawn_camera3d",
    command: "spawn camera3d",
    aliases: ["cam3d"],
    label: "Spawn Camera 3D",
    category: "Create",
    usage: ":spawn camera3d [name]",
    shortcut: "Space c k",
    description: "Spawn a 3D scene camera",
    runCommand: "spawn camera3d",
  },
  {
    id: "spawn_vfx_emitter",
    command: "spawn vfx_emitter",
    aliases: ["emitter"],
    label: "Spawn VFX Emitter Entity",
    category: "Create",
    usage: ":spawn vfx_emitter [name]",
    shortcut: "Space c p",
    description: "Spawn a GPU VFX emitter entity in the scene",
    runCommand: "spawn vfx_emitter",
  },
  {
    id: "enter_fly",
    command: "fly",
    aliases: ["nav", "move", "walk"],
    label: "Keyboard Scene Fly / Nav Mode",
    category: "Camera",
    usage: ":fly",
    shortcut: "Space f",
    description: "Fly around the scene smoothly with WASD+QE and look with HJKL/Arrows",
    runCommand: "fly",
  },
  {
    id: "focus_camera",
    command: "focus",
    aliases: ["frame", "center"],
    label: "Focus Camera on Selected Entity",
    category: "Camera",
    usage: ":focus",
    shortcut: "f",
    description: "Frame the currently selected entity in the viewport",
    runCommand: "focus",
  },
  {
    id: "camera_3d",
    command: "3d",
    aliases: ["mode-3d"],
    label: "Switch to 3D Camera",
    category: "Camera",
    shortcut: "Space 3",
    description: "Switch editor viewport to 3D perspective camera",
    runCommand: "3d",
  },
  {
    id: "camera_2d",
    command: "2d",
    aliases: ["mode-2d"],
    label: "Switch to 2D Camera",
    category: "Camera",
    shortcut: "Space 2",
    description: "Switch editor viewport to 2D orthographic camera",
    runCommand: "2d",
  },
  {
    id: "save_scene",
    command: "w",
    aliases: ["write", "save"],
    label: "Save Scene",
    category: "Scene",
    usage: ":w",
    shortcut: "Space w",
    description: "Save the current scene to disk",
    runCommand: "w",
  },
  {
    id: "save_scene_as",
    command: "wa",
    aliases: ["save-as"],
    label: "Save Scene As...",
    category: "Scene",
    usage: ":save-as",
    description: "Save the current scene to a new file",
    runCommand: "save-as",
  },
  {
    id: "rename_entity",
    command: "rename",
    aliases: ["rn"],
    label: "Rename Selected Entity",
    category: "Edit",
    usage: ":rename <new_name>",
    shortcut: "r (Outliner)",
    description: "Rename the currently selected scene entity",
    runCommand: "rename",
  },
  {
    id: "delete_selected",
    command: "delete",
    aliases: ["del", "rm"],
    label: "Delete Selected Entity",
    category: "Edit",
    usage: ":delete",
    shortcut: "dd (Outliner)",
    description: "Delete the currently selected scene entity",
    runCommand: "delete",
  },
  {
    id: "toggle_visibility",
    command: "hide",
    aliases: ["vis", "visibility", "show"],
    label: "Toggle Selected Entity Visibility",
    category: "Edit",
    shortcut: "za (Outliner)",
    description: "Hide or show the currently selected entity",
    runCommand: "hide",
  },
  {
    id: "undo",
    command: "undo",
    aliases: ["u"],
    label: "Undo",
    category: "Edit",
    shortcut: "u",
    description: "Undo the last scene edit",
    runCommand: "undo",
  },
  {
    id: "redo",
    command: "redo",
    aliases: [],
    label: "Redo",
    category: "Edit",
    shortcut: "Ctrl+r",
    description: "Redo the previously undone scene edit",
    runCommand: "redo",
  },
  {
    id: "gizmo_translate",
    command: "gizmo move",
    aliases: ["translate"],
    label: "Gizmo: Move",
    category: "Edit",
    shortcut: "w",
    description: "Switch transform gizmo to Move/Translate",
    runCommand: "gizmo move",
  },
  {
    id: "gizmo_rotate",
    command: "gizmo rotate",
    aliases: ["rotate"],
    label: "Gizmo: Rotate",
    category: "Edit",
    shortcut: "e",
    description: "Switch transform gizmo to Rotate",
    runCommand: "gizmo rotate",
  },
  {
    id: "gizmo_scale",
    command: "gizmo scale",
    aliases: ["scale"],
    label: "Gizmo: Scale",
    category: "Edit",
    shortcut: "r",
    description: "Switch transform gizmo to Scale",
    runCommand: "gizmo scale",
  },
  {
    id: "toggle_snap",
    command: "snap",
    aliases: ["toggle-snap"],
    label: "Toggle Gizmo Snap",
    category: "Edit",
    description: "Enable or disable grid/angle/scale snapping",
    runCommand: "snap",
  },
  {
    id: "toggle_space",
    command: "space",
    aliases: ["local", "world"],
    label: "Toggle Gizmo World/Local Space",
    category: "Edit",
    shortcut: "x",
    description: "Toggle transform gizmo between World and Local space",
    runCommand: "space",
  },
  {
    id: "toggle_colliders",
    command: "colliders",
    aliases: ["physics-debug"],
    label: "Toggle Physics Colliders",
    category: "Camera",
    shortcut: "Space g",
    description: "Toggle wireframe physics colliders in the viewport",
    runCommand: "colliders",
  },
  {
    id: "pie_play",
    command: "play",
    aliases: ["run", "pie"],
    label: "Play-In-Editor (Play/Resume)",
    category: "Play",
    shortcut: "F5 / Space p",
    description: "Start or resume Play-In-Editor simulation",
    runCommand: "play",
  },
  {
    id: "pie_pause",
    command: "pause",
    aliases: [],
    label: "Pause PIE",
    category: "Play",
    shortcut: "F6",
    description: "Pause active Play-In-Editor session",
    runCommand: "pause",
  },
  {
    id: "pie_stop",
    command: "stop",
    aliases: [],
    label: "Stop PIE",
    category: "Play",
    shortcut: "Esc / Shift+F5",
    description: "Stop Play-In-Editor and restore scene snapshot",
    runCommand: "stop",
  },
  {
    id: "pie_step",
    command: "step",
    aliases: [],
    label: "Step PIE Physics Frame",
    category: "Play",
    shortcut: "F10",
    description: "Advance Play-In-Editor by one fixed step",
    runCommand: "step",
  },
  {
    id: "panel_outliner",
    command: "outliner",
    aliases: ["hierarchy"],
    label: "Focus World Outliner",
    category: "Panel",
    shortcut: "1 / Space o",
    description: "Focus World Outliner for j/k tree navigation",
    runCommand: "outliner",
  },
  {
    id: "panel_viewport",
    command: "viewport",
    aliases: ["scene"],
    label: "Focus Viewport",
    category: "Panel",
    shortcut: "2 / Space v",
    description: "Focus 2D/3D scene Viewport",
    runCommand: "viewport",
  },
  {
    id: "panel_inspector",
    command: "inspector",
    aliases: ["props"],
    label: "Focus Inspector",
    category: "Panel",
    shortcut: "3 / Space i",
    description: "Focus Inspector panel",
    runCommand: "inspector",
  },
  {
    id: "panel_content",
    command: "content",
    aliases: ["assets", "browser"],
    label: "Focus Content Browser",
    category: "Panel",
    shortcut: "4 / Space b",
    description: "Focus Content Browser for h/j/k/l asset navigation",
    runCommand: "content",
  },
  {
    id: "panel_console",
    command: "console",
    aliases: ["logs"],
    label: "Focus Console",
    category: "Panel",
    shortcut: "5",
    description: "Open and focus Console logs panel",
    runCommand: "console",
  },
  {
    id: "panel_profiler",
    command: "profiler",
    aliases: ["perf"],
    label: "Focus Profiler",
    category: "Panel",
    shortcut: "6",
    description: "Open and focus Profiler panel",
    runCommand: "profiler",
  },
  {
    id: "toggle_zen",
    command: "zen",
    aliases: ["maximize", "only"],
    label: "Toggle Zen Layout (Maximize Viewport)",
    category: "Panel",
    shortcut: "Space z",
    description: "Collapse or restore side and bottom panels",
    runCommand: "zen",
  },
  {
    id: "tab_close",
    command: "bd",
    aliases: ["q", "close-tab"],
    label: "Close Active Asset Tab",
    category: "Panel",
    shortcut: "Ctrl+w c",
    description: "Close active VFX/Audio/Script/Model tab and return to Viewport",
    runCommand: "bd",
  },
  {
    id: "tab_next",
    command: "bn",
    aliases: ["tabnext"],
    label: "Next Workspace Tab",
    category: "Panel",
    shortcut: "gt",
    description: "Switch to the next center workspace tab",
    runCommand: "bn",
  },
  {
    id: "tab_prev",
    command: "bp",
    aliases: ["tabprev"],
    label: "Previous Workspace Tab",
    category: "Panel",
    shortcut: "gT",
    description: "Switch to the previous center workspace tab",
    runCommand: "bp",
  },
  {
    id: "open_help",
    command: "help",
    aliases: ["keys", "shortcuts"],
    label: "Vim Keyboard Help",
    category: "Panel",
    shortcut: "?",
    description: "Show keyboard-only Vim navigation and command cheat sheet",
    runCommand: "help",
  },
];

export const LEADER_TREE: LeaderChordOption[] = [
  {
    key: "c",
    label: "+Create Asset / Entity",
    group: true,
    children: [
      { key: "m", label: "3D Model (Blender .glb)", command: { kind: "create_model" } },
      { key: "v", label: "VFX Particle Effect", command: { kind: "create_vfx" } },
      { key: "a", label: "Audio DSP Graph", command: { kind: "create_audio" } },
      { key: "s", label: "Visual Script (.rhai)", command: { kind: "create_script" } },
      { key: "t", label: "Tilemap", command: { kind: "create_tilemap" } },
      { key: "f", label: "New Folder", command: { kind: "create_folder" } },
      { key: "e", label: "Empty Entity", command: { kind: "spawn_preset", preset: "empty" } },
      { key: "l", label: "Point Light", command: { kind: "spawn_preset", preset: "point_light" } },
      { key: "d", label: "Directional Light", command: { kind: "spawn_preset", preset: "directional_light" } },
      { key: "k", label: "Camera 3D", command: { kind: "spawn_preset", preset: "camera3d" } },
      { key: "p", label: "VFX Emitter Entity", command: { kind: "spawn_preset", preset: "vfx_emitter" } },
    ],
  },
  { key: "f", label: "Fly / Scene Nav (WASD + HJKL)", command: { kind: "enter_fly" } },
  { key: "w", label: "Save Scene", command: { kind: "save_scene" } },
  { key: "p", label: "Play / Stop PIE", command: { kind: "pie_play" } },
  { key: "o", label: "World Outliner", command: { kind: "focus_panel", panel: "outliner" } },
  { key: "v", label: "Viewport", command: { kind: "focus_panel", panel: "viewport" } },
  { key: "i", label: "Inspector", command: { kind: "focus_panel", panel: "inspector" } },
  { key: "b", label: "Content Browser", command: { kind: "focus_panel", panel: "content" } },
  { key: "3", label: "3D Camera", command: { kind: "camera_mode", mode: "3d" } },
  { key: "2", label: "2D Camera", command: { kind: "camera_mode", mode: "2d" } },
  { key: "g", label: "Toggle Colliders", command: { kind: "toggle_colliders" } },
  { key: "z", label: "Zen Layout", command: { kind: "toggle_zen" } },
  { key: "?", label: "Vim Help", command: { kind: "open_help" } },
];

const PRESET_ALIASES: Record<string, EntityPresetKind> = {
  empty: "empty",
  entity: "empty",
  cube: "cube3d",
  cube3d: "cube3d",
  sphere: "sphere3d",
  sphere3d: "sphere3d",
  plane: "plane3d",
  plane3d: "plane3d",
  dir_light: "directional_light",
  directional: "directional_light",
  directional_light: "directional_light",
  sun: "directional_light",
  light: "point_light",
  point: "point_light",
  point_light: "point_light",
  cam: "camera3d",
  cam3d: "camera3d",
  camera: "camera3d",
  camera3d: "camera3d",
  vfx: "vfx_emitter",
  emitter: "vfx_emitter",
  vfx_emitter: "vfx_emitter",
  sprite: "sprite2d",
  sprite2d: "sprite2d",
  quad: "quad2d",
  quad2d: "quad2d",
  circle: "circle2d",
  circle2d: "circle2d",
  cam2d: "camera2d",
  camera2d: "camera2d",
  point_light2d: "point_light2d",
  light2d: "point_light2d",
  spot_light2d: "spot_light2d",
  spot2d: "spot_light2d",
  directional_light2d: "directional_light2d",
  dir_light2d: "directional_light2d",
  shadow_caster2d: "shadow_caster2d",
  shadow2d: "shadow_caster2d",
};

/**
 * Parses a Vim ex-command (with or without leading `:`) into a structured action.
 */
export function parseVimCommand(rawInput: string): ParsedVimCommand | null {
  const stripped = rawInput.trim().replace(/^:+/, "").trim();
  if (!stripped) {
    return null;
  }

  const parts = stripped.split(/\s+/);
  const cmd = parts[0].toLowerCase();
  const rest = parts.slice(1).join(" ").trim();
  const optionalArg = rest.length > 0 ? rest : undefined;

  switch (cmd) {
    case "model":
    case "new-model":
    case "blender":
    case "glb":
      return { kind: "create_model", name: optionalArg };
    case "vfx":
    case "new-vfx":
    case "particles":
      return { kind: "create_vfx", name: optionalArg };
    case "audio":
    case "new-audio":
    case "agraph":
    case "sound":
    case "dsp":
      return { kind: "create_audio", name: optionalArg };
    case "script":
    case "new-script":
    case "vscript":
    case "rhai":
      return { kind: "create_script", name: optionalArg };
    case "mkdir":
    case "folder":
    case "new-folder":
      return { kind: "create_folder", name: optionalArg };
    case "tilemap":
    case "new-tilemap":
      return { kind: "create_tilemap" };
    case "spawn":
    case "add": {
      if (parts.length < 2) {
        return { kind: "open_add_menu" };
      }
      const presetKey = parts[1].toLowerCase().replace(/-/g, "_");
      const preset = PRESET_ALIASES[presetKey];
      if (!preset) {
        return { kind: "unknown", raw: stripped };
      }
      const entityName = parts.slice(2).join(" ").trim();
      return {
        kind: "spawn_preset",
        preset,
        name: entityName.length > 0 ? entityName : undefined,
      };
    }
    case "entity":
      return { kind: "spawn_preset", preset: "empty", name: optionalArg };
    case "light":
    case "point-light":
      return { kind: "spawn_preset", preset: "point_light", name: optionalArg };
    case "sun":
    case "dir-light":
      return { kind: "spawn_preset", preset: "directional_light", name: optionalArg };
    case "cam3d":
      return { kind: "spawn_preset", preset: "camera3d", name: optionalArg };
    case "emitter":
      return { kind: "spawn_preset", preset: "vfx_emitter", name: optionalArg };
    case "rename":
    case "rn":
      return { kind: "rename_entity", name: optionalArg };
    case "delete":
    case "del":
    case "rm":
      return { kind: "delete_selected" };
    case "hide":
    case "show":
    case "vis":
    case "visibility":
      return { kind: "toggle_visibility" };
    case "focus":
    case "frame":
    case "center":
      return { kind: "focus_camera" };
    case "fly":
    case "nav":
    case "walk":
      return { kind: "enter_fly" };
    case "w":
    case "write":
    case "save":
      return { kind: "save_scene" };
    case "wa":
    case "save-as":
      return { kind: "save_scene_as" };
    case "u":
    case "undo":
      return { kind: "undo" };
    case "redo":
      return { kind: "redo" };
    case "play":
    case "run":
    case "pie":
      return { kind: "pie_play" };
    case "pause":
      return { kind: "pie_pause" };
    case "stop":
      return { kind: "pie_stop" };
    case "step":
      return { kind: "pie_step" };
    case "2d":
    case "mode-2d":
      return { kind: "camera_mode", mode: "2d" };
    case "3d":
    case "mode-3d":
      return { kind: "camera_mode", mode: "3d" };
    case "gizmo": {
      const sub = (parts[1] ?? "").toLowerCase();
      if (sub === "move" || sub === "translate" || sub === "w") {
        return { kind: "gizmo_mode", mode: "translate" };
      }
      if (sub === "rotate" || sub === "rot" || sub === "e") {
        return { kind: "gizmo_mode", mode: "rotate" };
      }
      if (sub === "scale" || sub === "r") {
        return { kind: "gizmo_mode", mode: "scale" };
      }
      return { kind: "unknown", raw: stripped };
    }
    case "translate":
    case "move":
      return { kind: "gizmo_mode", mode: "translate" };
    case "rotate":
      return { kind: "gizmo_mode", mode: "rotate" };
    case "scale":
      return { kind: "gizmo_mode", mode: "scale" };
    case "space":
    case "local":
    case "world":
      return { kind: "toggle_gizmo_space" };
    case "snap":
    case "toggle-snap":
      return { kind: "toggle_gizmo_snap" };
    case "colliders":
    case "physics-debug":
      return { kind: "toggle_colliders" };
    case "outliner":
    case "hierarchy":
      return { kind: "focus_panel", panel: "outliner" };
    case "viewport":
    case "scene":
      return { kind: "focus_panel", panel: "viewport" };
    case "inspector":
    case "props":
      return { kind: "focus_panel", panel: "inspector" };
    case "content":
    case "assets":
    case "browser":
      return { kind: "focus_panel", panel: "content" };
    case "console":
    case "logs":
      return { kind: "focus_panel", panel: "console" };
    case "profiler":
    case "perf":
      return { kind: "focus_panel", panel: "profiler" };
    case "zen":
    case "maximize":
    case "only":
      return { kind: "toggle_zen" };
    case "tab": {
      const sub = (parts[1] ?? "").toLowerCase();
      if (sub === "next" || sub === "n") return { kind: "tab_next" };
      if (sub === "prev" || sub === "p") return { kind: "tab_prev" };
      if (sub === "close" || sub === "c") return { kind: "tab_close" };
      return { kind: "tab_viewport" };
    }
    case "bn":
    case "tabnext":
      return { kind: "tab_next" };
    case "bp":
    case "tabprev":
      return { kind: "tab_prev" };
    case "bd":
    case "q":
    case "close-tab":
      return { kind: "tab_close" };
    case "help":
    case "keys":
    case "shortcuts":
      return { kind: "open_help" };
    default:
      return { kind: "unknown", raw: stripped };
  }
}

/**
 * Ranks and filters Vim commands for the interactive `:` command bar / fuzzy palette.
 */
export function filterVimCommands(rawQuery: string): VimCommandSpec[] {
  const query = rawQuery.trim().replace(/^:+/, "").trim().toLowerCase();
  if (!query) {
    return VIM_COMMAND_CATALOG;
  }
  const scored: Array<{ score: number; spec: VimCommandSpec }> = [];
  for (const spec of VIM_COMMAND_CATALOG) {
    const cmd = spec.command.toLowerCase();
    const label = spec.label.toLowerCase();
    const aliases = spec.aliases.map((a) => a.toLowerCase());
    let score = 0;

    if (cmd === query || aliases.includes(query)) {
      score = 100;
    } else if (cmd.startsWith(query) || aliases.some((a) => a.startsWith(query))) {
      score = 80;
    } else if (label.startsWith(query)) {
      score = 65;
    } else if (
      cmd.includes(query) ||
      aliases.some((a) => a.includes(query)) ||
      label.includes(query)
    ) {
      score = 45;
    } else if (
      `${spec.category} ${spec.description} ${spec.shortcut ?? ""}`
        .toLowerCase()
        .includes(query)
    ) {
      score = 20;
    }

    if (score > 0) {
      scored.push({ score, spec });
    }
  }
  scored.sort((a, b) => b.score - a.score || a.spec.label.localeCompare(b.spec.label));
  return scored.map((entry) => entry.spec);
}

/**
 * Maps physical key codes (`KeyboardEvent.code`) to engine synthetic camera navigation
 * codes so keyboard-only scene FLY mode works across any OS keyboard layout (e.g. EN/RU).
 */
export function mapFlyKeyToNavCode(code: string): string | null {
  switch (code) {
    case "KeyW":
      return "NavFlyForward";
    case "KeyS":
      return "NavFlyBack";
    case "KeyA":
      return "NavFlyLeft";
    case "KeyD":
      return "NavFlyRight";
    case "KeyE":
      return "NavFlyUp";
    case "KeyQ":
      return "NavFlyDown";
    case "KeyH":
    case "ArrowLeft":
      return "NavLookLeft";
    case "KeyL":
    case "ArrowRight":
      return "NavLookRight";
    case "KeyK":
    case "ArrowUp":
      return "NavLookUp";
    case "KeyJ":
    case "ArrowDown":
      return "NavLookDown";
    case "Equal":
    case "NumpadAdd":
      return "NavZoomIn";
    case "Minus":
    case "NumpadSubtract":
      return "NavZoomOut";
    case "ShiftLeft":
    case "ShiftRight":
      return "NavFast";
    case "BracketRight":
      return "NavSpeedUp";
    case "BracketLeft":
      return "NavSpeedDown";
    case "Digit0":
      return "NavReset";
    default:
      return null;
  }
}

/**
 * Normalizes keyboard events to layout-independent Vim keys so normal-mode motions
 * (`h/j/k/l`, `:`, `/`, `?`, `Space`, digits) work even when a non-Latin layout (e.g. Russian) is active.
 */
export function normalizeVimKey(event: {
  key: string;
  code: string;
  shiftKey: boolean;
}): string {
  const { key, code, shiftKey } = event;
  if (key === "Escape" || code === "Escape") return "Escape";
  if (key === "Enter" || code === "Enter" || code === "NumpadEnter") return "Enter";
  if (key === "Backspace" || code === "Backspace") return "Backspace";
  if (key === "Tab" || code === "Tab") return "Tab";
  if (key === "Delete" || code === "Delete") return "Delete";
  if (key === " " || code === "Space") return "Space";
  if (key.startsWith("Arrow")) return key;

  // Preserve exact ASCII punctuation when available (respects layouts with different punctuation positions).
  if (key === ":" || key === ";" || key === "/" || key === "?" || key === "-" || key === "+" || key === "=") {
    return key;
  }
  if (/^[a-zA-Z0-9]$/.test(key)) {
    return key;
  }

  // Fallback for non-Latin layouts (e.g. Russian): map physical `Key*` / `Digit*` / standard Vim punctuation.
  if (code.startsWith("Key") && code.length === 4) {
    const ch = code[3].toLowerCase();
    return shiftKey ? ch.toUpperCase() : ch;
  }
  if (code.startsWith("Digit") && code.length === 6 && !shiftKey) {
    return code[5];
  }
  if (code === "Semicolon") {
    return shiftKey ? ":" : ";";
  }
  if (code === "Slash") {
    return shiftKey ? "?" : "/";
  }
  if (code === "Minus") {
    return shiftKey ? "_" : "-";
  }
  if (code === "Equal") {
    return shiftKey ? "+" : "=";
  }
  return key;
}

/**
 * Resolves a leader chord sequence (keys pressed after `Space`) against `LEADER_TREE`.
 */
export function resolveLeaderChord(
  sequence: string[],
): {
  kind: "matched";
  command: ParsedVimCommand;
} | {
  kind: "prefix";
  options: LeaderChordOption[];
} | {
  kind: "invalid";
} {
  let options = LEADER_TREE;
  for (let i = 0; i < sequence.length; i++) {
    const key = sequence[i];
    const match = options.find((opt) => opt.key === key);
    if (!match) {
      return { kind: "invalid" };
    }
    if (match.command && i === sequence.length - 1) {
      return { kind: "matched", command: match.command };
    }
    if (match.children) {
      options = match.children;
    } else {
      return { kind: "invalid" };
    }
  }
  return { kind: "prefix", options };
}

/**
 * Resolves pressing Enter in the Vim command palette, honoring explicit list
 * navigation (`ArrowDown`/`ArrowUp`/`Ctrl+n`/`Ctrl+p`) over raw input parsing
 * while preserving ex-command arguments (e.g. `:model hero`, `:spawn point_light Key`).
 */
export function resolvePaletteSubmission(
  rawInput: string,
  filteredCommands: ReadonlyArray<VimCommandSpec>,
  selectedIdx: number,
  userNavigatedList: boolean,
): ParsedVimCommand | null {
  const trimmed = rawInput.trim();
  const chosenSpec =
    selectedIdx >= 0 && selectedIdx < filteredCommands.length
      ? filteredCommands[selectedIdx]
      : filteredCommands[0];

  if (!trimmed) {
    return chosenSpec ? parseVimCommand(chosenSpec.runCommand) : null;
  }

  if (userNavigatedList && chosenSpec) {
    return parseVimCommand(chosenSpec.runCommand);
  }

  const parsed = parseVimCommand(trimmed);
  if (parsed && parsed.kind !== "unknown") {
    return parsed;
  }
  if (chosenSpec) {
    return parseVimCommand(chosenSpec.runCommand);
  }
  return parsed;
}
