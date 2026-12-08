import type { AudioGraphError, AudioGraphSpec } from "../lib/audioGraph";
import type { VfxEffectSpec, VfxValidationError } from "../lib/vfx";
import type { VisualDiagnostic, VisualScriptGraph } from "../lib/visualScript";

export const PROTOCOL_VERSION = 1;
export const FRAME_MAGIC = "BV9F";
export const FRAME_HEADER_BYTES = 28;

export type WorldMode = "2d" | "3d" | "hybrid";
export type ViewportMode = "offscreen" | "native_window";
export type ViewportCameraMode = "3d" | "2d";
export type GizmoMode = "translate" | "rotate" | "scale";
export type GizmoSpace = "world" | "local";

export interface GizmoSnapConfig {
  enabled: boolean;
  translate_step: number;
  translate_step_2d: number;
  rotate_step_degrees: number;
  scale_step: number;
}

export interface GizmoStatePayload {
  mode: GizmoMode;
  space: GizmoSpace;
  snap: GizmoSnapConfig;
}

export type EntityPresetKind =
  | "empty"
  | "cube3d"
  | "sphere3d"
  | "plane3d"
  | "directional_light"
  | "point_light"
  | "camera3d"
  | "sprite2d"
  | "quad2d"
  | "circle2d"
  | "camera2d"
  | "vfx_emitter"
  | "point_light2d"
  | "spot_light2d"
  | "directional_light2d"
  | "shadow_caster2d";

export type LogLevel = "trace" | "debug" | "info" | "warn" | "error";

export interface EditorLogEntry {
  level: LogLevel;
  target: string;
  message: string;
}

export interface FrameMetrics {
  fps: number;
  frame_time_ms: number;
  entity_count: number;
  scene_entity_count: number;
}

export interface SceneTreeNode {
  guid: string;
  entity_bits: number;
  name: string;
  parent_guid: string | null;
  visible: boolean;
  children: SceneTreeNode[];
  components: string[];
  prefab_path?: string | null;
  is_prefab_member?: boolean;
}

export type PointerButtonCode = "left" | "right" | "middle";

export interface InputModifiers {
  shift: boolean;
  ctrl: boolean;
  alt: boolean;
  meta: boolean;
}

export type ViewportInputEvent =
  | {
      kind: "pointer_move";
      x: number;
      y: number;
      delta_x: number;
      delta_y: number;
    }
  | {
      kind: "pointer_button";
      button: PointerButtonCode;
      pressed: boolean;
      x: number;
      y: number;
      modifiers: InputModifiers;
    }
  | {
      kind: "wheel";
      delta_x: number;
      delta_y: number;
      modifiers: InputModifiers;
    }
  | {
      kind: "key";
      code: string;
      pressed: boolean;
      modifiers: InputModifiers;
    }
  | {
      kind: "resize";
      width: number;
      height: number;
      scale_factor: number;
    }
  | {
      kind: "focus_changed";
      focused: boolean;
    };

export type ClientIpcMessage =
  | {
      type: "hello";
      protocol_version: number;
      client_name: string;
    }
  | {
      type: "viewport_input";
      event: ViewportInputEvent;
    }
  | {
      type: "set_viewport_mode";
      mode: ViewportMode;
    }
  | {
      type: "set_camera_mode";
      camera_mode: ViewportCameraMode;
    }
  | {
      type: "select_entities";
      guids: string[];
    }
  | {
      type: "set_gizmo_state";
      mode: GizmoMode;
      space: GizmoSpace;
      snap: GizmoSnapConfig;
    }
  | {
      type: "set_viewport_paused";
      paused: boolean;
    }
  | {
      type: "ping";
      nonce: number;
    };

export interface WelcomePayload {
  protocol_version: number;
  project_name: string;
  world_mode: WorldMode;
  scene_name: string;
  scene_path: string | null;
  viewport_mode: ViewportMode;
  camera_mode: ViewportCameraMode;
}

export interface ViewportStatePayload {
  viewport_mode: ViewportMode;
  camera_mode: ViewportCameraMode;
  width: number;
  height: number;
}

export interface HistoryStatePayload {
  can_undo: boolean;
  can_redo: boolean;
  undo_label: string | null;
  redo_label: string | null;
  undo_len: number;
  redo_len: number;
}

export interface HistoryStepResult {
  applied: boolean;
  label: string | null;
  state: HistoryStatePayload;
}

export type PieState = "editing" | "playing" | "paused";

export interface PieStatePayload {
  state: PieState;
  fixed_steps: number;
  frame_count: number;
  elapsed_secs: number;
  using_scene_camera: boolean;
}

export interface PieStepParams {
  steps?: number;
}

export type PieStateResult = PieStatePayload;

export type ServerIpcMessage =
  | ({ type: "welcome" } & WelcomePayload)
  | { type: "hierarchy_snapshot"; roots: SceneTreeNode[] }
  | { type: "selection_changed"; guids: string[] }
  | ({ type: "viewport_state_changed" } & ViewportStatePayload)
  | ({ type: "gizmo_state_changed" } & GizmoStatePayload)
  | { type: "inspector_refresh"; guids: string[] }
  | { type: "history_state_changed"; state: HistoryStatePayload }
  | { type: "pie_state_changed"; state: PieStatePayload }
  | { type: "assets_changed"; revision: number }
  | { type: "log"; entry: EditorLogEntry }
  | { type: "metrics"; metrics: FrameMetrics }
  | { type: "pong"; nonce: number }
  | { type: "error"; message: string };

export interface ViewportFrameHeader {
  protocol_version: number;
  frame_id: number;
  width: number;
  height: number;
  format: number;
  payload_len: number;
}

export interface DecodedViewportFrame {
  header: ViewportFrameHeader;
  pixels: Uint8ClampedArray<ArrayBuffer>;
}

export interface SceneNewParams {
  name: string;
  world_mode: WorldMode;
}

export interface SceneLoadParams {
  path: string;
}

export interface SceneSaveParams {
  path?: string | null;
  name?: string | null;
}

export interface SceneOperationResult {
  name: string;
  path: string | null;
  world_mode: WorldMode;
  entity_count: number;
}

export interface WorldTreeResult {
  scene_name: string;
  scene_path: string | null;
  world_mode: WorldMode;
  roots: SceneTreeNode[];
}

export interface SpawnPresetParams {
  preset: EntityPresetKind;
  name?: string | null;
  parent_guid?: string | null;
  position?: [number, number, number] | null;
}

export interface SpawnPresetResult {
  guid: string;
  entity_bits: number;
  name: string;
}

export interface SetViewportModeResult {
  mode: ViewportMode;
}

export interface DeleteEntityResult {
  deleted_guids: string[];
}

export interface ReparentEntityResult {
  guid: string;
  parent_guid: string | null;
}

export interface ComponentMutationResult {
  guid: string;
  type_path: string;
}

export interface PrefabInstanceData {
  prefab_path: string;
  root_source_guid: string;
  overrides: Record<string, string>;
}

export interface PrefabMemberData {
  instance_root_guid: string;
  source_guid: string;
}

export interface PrefabSaveParams {
  root_guid: string;
  path: string;
  name?: string | null;
}

export interface PrefabSaveResult {
  prefab_path: string;
  root_source_guid: string;
  entity_count: number;
}

export interface PrefabSpawnParams {
  path: string;
  parent_guid?: string | null;
  position?: [number, number, number] | null;
}

export interface PrefabSpawnResult {
  guid: string;
  entity_bits: number;
  name: string;
  prefab_path: string;
}

export interface PrefabApplyResult {
  prefab_path: string;
  updated_guids: string[];
}

export interface PrefabRevertResult {
  prefab_path: string;
  reverted_guids: string[];
}

export interface PrefabFileEntry {
  name: string;
  relative_path: string;
  absolute_path: string;
}

export interface PrefabListResult {
  prefabs: PrefabFileEntry[];
}

export interface BrpSchemaRef {
  type?: {
    $ref?: string;
  };
  $ref?: string;
}

export interface BrpSchemaComponentInfo {
  mutable?: boolean;
  storageType?: string;
  isSendAndSync?: boolean;
  requiredComponentTypes?: string[];
  relationshipKind?: string;
}

export interface BrpSchemaType {
  type?: string | string[];
  kind?: string;
  shortPath?: string;
  typePath?: string;
  crateName?: string;
  modulePath?: string;
  reflectTypes?: string[];
  componentInfo?: BrpSchemaComponentInfo;
  properties?: Record<string, BrpSchemaRef>;
  required?: string[];
  prefixItems?: BrpSchemaRef[];
  items?: BrpSchemaRef | boolean;
  oneOf?: Array<string | BrpSchemaType>;
  additionalProperties?: boolean | BrpSchemaRef;
}

export type BrpRegistrySchema = Record<string, BrpSchemaType>;

export interface BrpGetComponentsResponse {
  components: Record<string, unknown>;
  errors?: Record<string, { code: number; message: string }>;
}

export type AssetKind =
  | "audio"
  | "image"
  | "gltf_model"
  | "prefab"
  | "scene"
  | "tilemap"
  | "script"
  | "material"
  | "vfx"
  | "nav_mesh"
  | "behavior_tree"
  | "world_partition"
  | "terrain"
  | "foliage"
  | "net_config"
  | "unknown";

export type TextureFilterMode = "linear" | "nearest";

export interface AtlasGridSettings {
  tile_size: [number, number];
  columns: number;
  rows: number;
  padding: [number, number];
  offset: [number, number];
}

export interface ImageImportSettings {
  filter_mode: TextureFilterMode;
  srgb: boolean;
  atlas_grid: AtlasGridSettings | null;
}

export interface GltfImportSettings {
  scale: number;
  generate_normals_and_tangents: boolean;
  load_meshes: boolean;
  load_materials: boolean;
  load_cameras: boolean;
  load_lights: boolean;
  load_animations: boolean;
}

export interface TilemapImportSettings {
  pixels_per_unit: number;
}

export type AssetImportSettings =
  | ({ kind: "image" } & ImageImportSettings)
  | ({ kind: "gltf" } & GltfImportSettings)
  | ({ kind: "tilemap" } & TilemapImportSettings)
  | { kind: "generic" };

export interface SubAssetInfo {
  label: string;
  kind: string;
  name: string;
}

export interface AssetRecord {
  uuid: string;
  relative_path: string;
  name: string;
  kind: AssetKind;
  file_size: number;
  modified_ms: number;
  source_hash: string;
  tags: string[];
  dependencies: string[];
  dependents: string[];
  sub_assets: SubAssetInfo[];
  import_settings: AssetImportSettings;
  has_thumbnail: boolean;
}

export interface AssetFolderEntry {
  relative_path: string;
  name: string;
}

export interface AssetRegistrySnapshot {
  root_dir: string;
  folders: AssetFolderEntry[];
  assets: AssetRecord[];
}

export interface AssetListParams {
  folder?: string | null;
  kind?: AssetKind | null;
  search?: string | null;
  tag?: string | null;
}

export interface AssetImportResult {
  imported: AssetRecord[];
}

export interface AssetDeleteResult {
  deleted_uuid: string;
  dependents: string[];
}

export interface AssetThumbnailResult {
  uuid: string;
  ready: boolean;
  data_url: string | null;
}

export interface AssetSpawnInViewportResult {
  guid: string;
  entity_bits: number;
  name: string;
}

export interface VScriptLoadParams {
  asset_uuid?: string | null;
  script_path?: string | null;
}

export interface VScriptLoadResult {
  asset_uuid: string | null;
  script_path: string;
  has_graph: boolean;
  graph: VisualScriptGraph;
  rhai_source: string;
  line_to_node: Record<string, string>;
  diagnostics: VisualDiagnostic[];
}

export interface VScriptCompileParams {
  graph: VisualScriptGraph;
}

export interface VScriptCompileResult {
  ok: boolean;
  rhai_source: string;
  line_to_node: Record<string, string>;
  diagnostics: VisualDiagnostic[];
}

export interface VScriptDecompileParams {
  rhai_source: string;
  existing_graph?: VisualScriptGraph | null;
}

export interface VScriptDecompileResult {
  ok: boolean;
  graph: VisualScriptGraph;
  line_to_node: Record<string, string>;
  diagnostics: VisualDiagnostic[];
}

export interface VScriptSaveParams {
  asset_uuid?: string | null;
  script_path: string;
  graph: VisualScriptGraph;
}

export interface VScriptSaveResult {
  saved: boolean;
  asset_uuid: string | null;
  script_path: string;
  graph_path: string;
  rhai_source: string;
  line_to_node: Record<string, string>;
  diagnostics: VisualDiagnostic[];
}

export interface VScriptDiagnosticsParams {
  asset_uuid?: string | null;
  script_path?: string | null;
}

export interface VScriptDiagnosticsResult {
  diagnostics: VisualDiagnostic[];
}

export interface AudioGraphLoadParams {
  path: string;
}

export interface AudioGraphLoadResult {
  path: string;
  exists: boolean;
  graph: AudioGraphSpec;
  errors: AudioGraphError[];
}

export interface AudioGraphValidateParams {
  graph: AudioGraphSpec;
}

export interface AudioGraphValidateResult {
  ok: boolean;
  errors: AudioGraphError[];
}

export interface AudioGraphSaveParams {
  path: string;
  graph: AudioGraphSpec;
}

export interface AudioGraphSaveResult {
  saved: boolean;
  path: string;
  errors: AudioGraphError[];
}

export interface AudioGraphPreviewParams {
  graph: AudioGraphSpec;
  parameters?: Record<string, number>;
  duration_secs?: number;
}

export interface AudioGraphPreviewResult {
  ok: boolean;
  peak_l: number;
  peak_r: number;
  rms: number;
  waveform: number[];
  errors: AudioGraphError[];
}

export interface AudioGraphSetParamParams {
  guid?: string;
  name: string;
  value: number;
}

export interface AudioGraphSetParamResult {
  ok: boolean;
}

export interface VfxLoadParams {
  path: string;
}

export interface VfxLoadResult {
  path: string;
  exists: boolean;
  effect: VfxEffectSpec;
  errors: VfxValidationError[];
}

export interface VfxValidateParams {
  effect: VfxEffectSpec;
}

export interface VfxValidateResult {
  ok: boolean;
  errors: VfxValidationError[];
}

export interface VfxSaveParams {
  path: string;
  effect: VfxEffectSpec;
}

export interface VfxSaveResult {
  saved: boolean;
  path: string;
  errors: VfxValidationError[];
}

export interface VfxPreviewParams {
  effect: VfxEffectSpec;
  duration_secs?: number;
  dt_secs?: number;
  seed?: number;
  max_particles?: number;
}

export interface VfxPreviewParticle {
  position: [number, number, number];
  velocity: [number, number, number];
  color: [number, number, number, number];
  size: number;
  age_ratio: number;
  emitter_index: number;
}

export interface VfxPreviewResult {
  ok: boolean;
  errors: VfxValidationError[];
  simulated_secs: number;
  alive_count: number;
  collision_hits: number;
  bounds_min: [number, number, number];
  bounds_max: [number, number, number];
  particles: VfxPreviewParticle[];
}

export interface VfxStatsResult {
  vfx_enabled: boolean;
  lighting_2d_enabled: boolean;
  max_particles_per_emitter: number;
  shadow_ray_steps: number;
  emitter_entity_count: number;
  gpu_emitter_count: number;
  allocated_gpu_particles: number;
  light_2d_count: number;
  shadow_caster_2d_count: number;
  normal_map_2d_count: number;
}

export interface VfxBurstParams {
  guid?: string;
  count?: number;
}

export interface VfxBurstResult {
  triggered: number;
}
