import type {
  EditorBrushTarget,
  FoliageBrushParams,
  FoliageInspectResult,
  FoliageSpecies,
  TerrainBrushParams,
  TerrainInspectResult,
  TerrainLayer,
  TerrainToolStatePayload,
} from "../lib/terrainFoliage";
import type {
  ConditionerConfig,
  NetAssetPayload,
  NetConfigAsset,
  NetRole,
  NetStatusPayload,
} from "../lib/networking";
import type {
  AssetDeleteResult,
  AssetFolderEntry,
  AssetImportResult,
  AssetImportSettings,
  AssetListParams,
  AssetRecord,
  AssetRegistrySnapshot,
  AssetSpawnInViewportResult,
  AssetThumbnailResult,
  AudioGraphLoadParams,
  AudioGraphLoadResult,
  AudioGraphPreviewParams,
  AudioGraphPreviewResult,
  AudioGraphSaveParams,
  AudioGraphSaveResult,
  AudioGraphSetParamParams,
  AudioGraphSetParamResult,
  VfxBurstParams,
  VfxBurstResult,
  VfxLoadParams,
  VfxLoadResult,
  VfxPreviewParams,
  VfxPreviewResult,
  VfxSaveParams,
  VfxSaveResult,
  VfxStatsResult,
  VfxValidateParams,
  VfxValidateResult,
  AudioGraphValidateParams,
  AudioGraphValidateResult,
  BrpGetComponentsResponse,
  BrpRegistrySchema,
  ComponentMutationResult,
  DeleteEntityResult,
  HistoryStatePayload,
  HistoryStepResult,
  PieStateResult,
  PieStepParams,
  PrefabApplyResult,
  PrefabListResult,
  PrefabRevertResult,
  PrefabSaveParams,
  PrefabSaveResult,
  PrefabSpawnParams,
  PrefabSpawnResult,
  ReparentEntityResult,
  SceneLoadParams,
  SceneNewParams,
  SceneOperationResult,
  SceneSaveParams,
  SetViewportModeResult,
  SpawnPresetParams,
  SpawnPresetResult,
  ViewportMode,
  VScriptCompileParams,
  VScriptCompileResult,
  VScriptDecompileParams,
  VScriptDecompileResult,
  VScriptDiagnosticsParams,
  VScriptDiagnosticsResult,
  VScriptLoadParams,
  VScriptLoadResult,
  VScriptSaveParams,
  VScriptSaveResult,
  WorldTreeResult,
} from "./types";

interface JsonRpcErrorPayload {
  code: number;
  message: string;
  data?: unknown;
}

export class BrpRpcError extends Error {
  public readonly method: string;
  public readonly code: number;
  public readonly rpcMessage: string;
  public readonly data?: unknown;

  constructor(
    method: string,
    code: number,
    rpcMessage: string,
    data?: unknown,
  ) {
    super(`BRP '${method}' error (${code}): ${rpcMessage}`);
    this.name = "BrpRpcError";
    this.method = method;
    this.code = code;
    this.rpcMessage = rpcMessage;
    this.data = data;
  }
}

interface JsonRpcResponse<T> {
  jsonrpc: string;
  id: number;
  result?: T;
  error?: JsonRpcErrorPayload;
}

/** Normalized per-asset entry returned by `BrpClient.getAssetThumbnails`. */
export interface AssetThumbnailBatchEntry {
  uuid: string;
  ready: boolean;
  data_url?: string;
}

const THUMBNAIL_FALLBACK_CONCURRENCY = 6;
const registrySchemaCache = new Map<string, BrpRegistrySchema>();
const registrySchemaInFlight = new Map<string, Promise<BrpRegistrySchema>>();
const engineSchemaUnsupportedUrls = new Set<string>();
const batchThumbnailsUnsupportedUrls = new Set<string>();

function isMethodUnavailableError(err: unknown): boolean {
  if (!(err instanceof BrpRpcError)) {
    return false;
  }
  return (
    err.code === -32601 ||
    /not found|unknown method|unsupported|no handler/i.test(err.rpcMessage)
  );
}

function normalizeThumbnailBatchEntry(
  fallbackUuid: string,
  raw: unknown,
): AssetThumbnailBatchEntry | null {
  if (!raw || typeof raw !== "object") {
    return null;
  }
  const obj = raw as { uuid?: unknown; ready?: unknown; data_url?: unknown };
  const uuid = typeof obj.uuid === "string" && obj.uuid ? obj.uuid : fallbackUuid;
  const ready = Boolean(obj.ready);
  const data_url =
    typeof obj.data_url === "string" && obj.data_url.length > 0
      ? obj.data_url
      : undefined;
  return data_url !== undefined ? { uuid, ready, data_url } : { uuid, ready };
}

function normalizeThumbnailBatchResponse(
  raw: unknown,
): Record<string, AssetThumbnailBatchEntry> {
  const out: Record<string, AssetThumbnailBatchEntry> = {};
  if (!raw || typeof raw !== "object") {
    return out;
  }
  const source =
    "thumbnails" in (raw as Record<string, unknown>) &&
    (raw as { thumbnails?: unknown }).thumbnails !== undefined
      ? (raw as { thumbnails: unknown }).thumbnails
      : raw;
  if (Array.isArray(source)) {
    for (const item of source) {
      const normalized = normalizeThumbnailBatchEntry("", item);
      if (normalized && normalized.uuid) {
        out[normalized.uuid] = normalized;
      }
    }
    return out;
  }
  if (source && typeof source === "object") {
    for (const [key, value] of Object.entries(source as Record<string, unknown>)) {
      const normalized = normalizeThumbnailBatchEntry(key, value);
      if (normalized && normalized.uuid) {
        out[normalized.uuid] = normalized;
      }
    }
  }
  return out;
}

/** Clears cached registry schema and capability probes (used on host restarts or tests). */
export function clearRegistrySchemaCache(cacheKey?: string): void {
  if (cacheKey === undefined) {
    registrySchemaCache.clear();
    registrySchemaInFlight.clear();
    engineSchemaUnsupportedUrls.clear();
    batchThumbnailsUnsupportedUrls.clear();
    return;
  }
  registrySchemaCache.delete(cacheKey);
  registrySchemaInFlight.delete(cacheKey);
}

export class BrpClient {
  private nextId = 1;
  private readonly baseUrl: string;
  private readonly sessionKey: string;

  constructor(
    baseUrl: string,
    sessionKey?: string,
  ) {
    this.baseUrl = baseUrl;
    this.sessionKey = sessionKey ?? baseUrl;
  }

  async call<T>(
    method: string,
    params?: unknown,
    signal?: AbortSignal,
  ): Promise<T> {
    const id = this.nextId++;
    const response = await fetch(this.baseUrl, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
      },
      body: JSON.stringify({
        jsonrpc: "2.0",
        id,
        method,
        params: params ?? null,
      }),
      signal,
    });

    if (!response.ok) {
      throw new Error(`HTTP ${response.status} while calling BRP method '${method}'`);
    }

    const payload = (await response.json()) as JsonRpcResponse<T>;
    if (payload.error) {
      throw new BrpRpcError(
        method,
        payload.error.code,
        payload.error.message,
        payload.error.data,
      );
    }

    if (payload.result === undefined) {
      return null as T;
    }
    return payload.result;
  }

  /**
   * Fetches the BRP type registry schema using the compact cached `"engine.registry.schema"`
   * endpoint with automatic fallback to `"registry.schema"` on older hosts. Results are cached
   * per session key so WebSocket reconnects never re-fetch or re-parse the multi-MB schema.
   */
  getRegistrySchema(options?: {
    cacheKey?: string;
    forceRefresh?: boolean;
    signal?: AbortSignal;
  }): Promise<BrpRegistrySchema> {
    const key = options?.cacheKey ?? this.sessionKey;
    if (!options?.forceRefresh) {
      const cached = registrySchemaCache.get(key);
      if (cached) {
        return Promise.resolve(cached);
      }
      const pending = registrySchemaInFlight.get(key);
      if (pending) {
        return pending;
      }
    }

    const fetchTask = (async () => {
      let schema: BrpRegistrySchema;
      if (engineSchemaUnsupportedUrls.has(this.baseUrl)) {
        schema = await this.call<BrpRegistrySchema>(
          "registry.schema",
          undefined,
          options?.signal,
        );
      } else {
        try {
          schema = await this.call<BrpRegistrySchema>(
            "engine.registry.schema",
            undefined,
            options?.signal,
          );
        } catch (err) {
          if (!isMethodUnavailableError(err)) {
            throw err;
          }
          engineSchemaUnsupportedUrls.add(this.baseUrl);
          schema = await this.call<BrpRegistrySchema>(
            "registry.schema",
            undefined,
            options?.signal,
          );
        }
      }
      registrySchemaCache.set(key, schema);
      return schema;
    })().finally(() => {
      if (registrySchemaInFlight.get(key) === fetchTask) {
        registrySchemaInFlight.delete(key);
      }
    });

    registrySchemaInFlight.set(key, fetchTask);
    return fetchTask;
  }

  getWorldTree(): Promise<WorldTreeResult> {
    return this.call<WorldTreeResult>("engine.world.tree");
  }

  newScene(params: SceneNewParams): Promise<SceneOperationResult> {
    return this.call<SceneOperationResult>("engine.scene.new", params);
  }

  loadScene(params: SceneLoadParams): Promise<SceneOperationResult> {
    return this.call<SceneOperationResult>("engine.scene.load", params);
  }

  saveScene(params: SceneSaveParams = {}): Promise<SceneOperationResult> {
    return this.call<SceneOperationResult>("engine.scene.save", params);
  }

  spawnPreset(params: SpawnPresetParams): Promise<SpawnPresetResult> {
    return this.call<SpawnPresetResult>("engine.entity.spawn_preset", params);
  }

  setViewportMode(mode: ViewportMode): Promise<SetViewportModeResult> {
    return this.call<SetViewportModeResult>("engine.viewport.set_mode", { mode });
  }

  getComponents(
    entityBits: number,
    components: string[],
    strict = false,
    signal?: AbortSignal,
  ): Promise<BrpGetComponentsResponse> {
    return this.call<BrpGetComponentsResponse>(
      "world.get_components",
      {
        entity: entityBits,
        components,
        strict,
      },
      signal,
    );
  }

  insertComponents(
    entityBits: number,
    components: Record<string, unknown>,
  ): Promise<null> {
    return this.call<null>("world.insert_components", {
      entity: entityBits,
      components,
    });
  }

  removeComponents(entityBits: number, components: string[]): Promise<null> {
    return this.call<null>("world.remove_components", {
      entity: entityBits,
      components,
    });
  }

  despawnEntity(entityBits: number): Promise<null> {
    return this.call<null>("world.despawn_entity", {
      entity: entityBits,
    });
  }

  reparentEntities(entities: number[], parent: number | null): Promise<null> {
    return this.call<null>("world.reparent_entities", {
      entities,
      parent,
    });
  }

  undo(): Promise<HistoryStepResult> {
    return this.call<HistoryStepResult>("engine.history.undo");
  }

  redo(): Promise<HistoryStepResult> {
    return this.call<HistoryStepResult>("engine.history.redo");
  }

  getHistoryState(): Promise<HistoryStatePayload> {
    return this.call<HistoryStatePayload>("engine.history.state");
  }

  deleteEntity(guid: string): Promise<DeleteEntityResult> {
    return this.call<DeleteEntityResult>("engine.entity.delete", { guid });
  }

  reparentEntity(
    guid: string,
    parentGuid: string | null,
  ): Promise<ReparentEntityResult> {
    return this.call<ReparentEntityResult>("engine.entity.reparent", {
      guid,
      parent_guid: parentGuid,
    });
  }

  setComponent(
    guid: string,
    typePath: string,
    value: unknown,
    mergeKey?: string,
    label?: string,
  ): Promise<ComponentMutationResult> {
    return this.call<ComponentMutationResult>("engine.component.set", {
      guid,
      type_path: typePath,
      value,
      merge_key: mergeKey ?? null,
      label: label ?? null,
    });
  }

  addComponent(
    guid: string,
    typePath: string,
    value: unknown,
  ): Promise<ComponentMutationResult> {
    return this.call<ComponentMutationResult>("engine.component.add", {
      guid,
      type_path: typePath,
      value,
    });
  }

  removeComponent(
    guid: string,
    typePath: string,
  ): Promise<ComponentMutationResult> {
    return this.call<ComponentMutationResult>("engine.component.remove", {
      guid,
      type_path: typePath,
    });
  }

  savePrefab(params: PrefabSaveParams): Promise<PrefabSaveResult> {
    return this.call<PrefabSaveResult>("engine.prefab.save", params);
  }

  spawnPrefab(params: PrefabSpawnParams): Promise<PrefabSpawnResult> {
    return this.call<PrefabSpawnResult>("engine.prefab.spawn", params);
  }

  applyPrefab(guid: string): Promise<PrefabApplyResult> {
    return this.call<PrefabApplyResult>("engine.prefab.apply", { guid });
  }

  revertPrefab(
    guid: string,
    typePath?: string | null,
  ): Promise<PrefabRevertResult> {
    return this.call<PrefabRevertResult>("engine.prefab.revert", {
      guid,
      type_path: typePath ?? null,
    });
  }

  listPrefabs(): Promise<PrefabListResult> {
    return this.call<PrefabListResult>("engine.prefab.list");
  }

  listAssets(params: AssetListParams = {}): Promise<AssetRegistrySnapshot> {
    return this.call<AssetRegistrySnapshot>("engine.asset.list", params);
  }

  importAssets(sourcePaths: string[], targetFolder = ""): Promise<AssetImportResult> {
    return this.call<AssetImportResult>("engine.asset.import", {
      source_paths: sourcePaths,
      target_folder: targetFolder,
    });
  }

  moveAsset(uuid: string, newRelativePath: string): Promise<AssetRecord> {
    return this.call<AssetRecord>("engine.asset.move", {
      uuid,
      new_relative_path: newRelativePath,
    });
  }

  deleteAsset(uuid: string, force = false): Promise<AssetDeleteResult> {
    return this.call<AssetDeleteResult>("engine.asset.delete", { uuid, force });
  }

  createAssetFolder(relativePath: string): Promise<AssetFolderEntry> {
    return this.call<AssetFolderEntry>("engine.asset.create_folder", {
      relative_path: relativePath,
    });
  }

  updateAssetSettings(
    uuid: string,
    importSettings: AssetImportSettings,
    tags?: string[] | null,
  ): Promise<AssetRecord> {
    return this.call<AssetRecord>("engine.asset.update_settings", {
      uuid,
      import_settings: importSettings,
      tags: tags ?? null,
    });
  }

  getAssetThumbnail(
    uuid: string,
    signal?: AbortSignal,
  ): Promise<AssetThumbnailResult> {
    return this.call<AssetThumbnailResult>(
      "engine.asset.thumbnail",
      { uuid },
      signal,
    );
  }

  /**
   * Fetches thumbnails for multiple asset UUIDs in a single `"engine.asset.thumbnails"` RPC,
   * automatically falling back to bounded parallel `"engine.asset.thumbnail"` calls on older hosts.
   */
  async getAssetThumbnails(
    uuids: string[],
    signal?: AbortSignal,
  ): Promise<Record<string, AssetThumbnailBatchEntry>> {
    const uniqueUuids = Array.from(new Set(uuids.filter(Boolean)));
    if (uniqueUuids.length === 0) {
      return {};
    }

    if (!batchThumbnailsUnsupportedUrls.has(this.baseUrl)) {
      try {
        const raw = await this.call<unknown>(
          "engine.asset.thumbnails",
          { uuids: uniqueUuids },
          signal,
        );
        return normalizeThumbnailBatchResponse(raw);
      } catch (err) {
        if (!isMethodUnavailableError(err)) {
          throw err;
        }
        batchThumbnailsUnsupportedUrls.add(this.baseUrl);
      }
    }

    const results: Record<string, AssetThumbnailBatchEntry> = {};
    let cursor = 0;
    const workerCount = Math.min(THUMBNAIL_FALLBACK_CONCURRENCY, uniqueUuids.length);
    const workers = Array.from({ length: workerCount }, async () => {
      while (cursor < uniqueUuids.length) {
        if (signal?.aborted) {
          return;
        }
        const index = cursor++;
        const uuid = uniqueUuids[index]!;
        try {
          const single = await this.getAssetThumbnail(uuid, signal);
          results[uuid] = single.data_url
            ? { uuid: single.uuid || uuid, ready: single.ready, data_url: single.data_url }
            : { uuid: single.uuid || uuid, ready: single.ready };
        } catch (err) {
          if (signal?.aborted || (err instanceof Error && err.name === "AbortError")) {
            return;
          }
          // Non-fatal individual thumbnail failure; skip entry cleanly.
        }
      }
    });
    await Promise.all(workers);
    return results;
  }

  spawnAssetInViewport(
    uuid: string,
    x: number,
    y: number,
  ): Promise<AssetSpawnInViewportResult> {
    return this.call<AssetSpawnInViewportResult>("engine.asset.spawn_in_viewport", {
      uuid,
      x,
      y,
    });
  }

  rescanAssets(params: AssetListParams = {}): Promise<AssetRegistrySnapshot> {
    return this.call<AssetRegistrySnapshot>("engine.asset.rescan", params);
  }

  piePlay(): Promise<PieStateResult> {
    return this.call<PieStateResult>("engine.pie.play");
  }

  piePause(): Promise<PieStateResult> {
    return this.call<PieStateResult>("engine.pie.pause");
  }

  pieStep(params: PieStepParams = {}): Promise<PieStateResult> {
    return this.call<PieStateResult>("engine.pie.step", {
      steps: params.steps ?? 1,
    });
  }

  pieStop(): Promise<PieStateResult> {
    return this.call<PieStateResult>("engine.pie.stop");
  }

  getPieState(): Promise<PieStateResult> {
    return this.call<PieStateResult>("engine.pie.state");
  }

  vscriptLoad(params: VScriptLoadParams): Promise<VScriptLoadResult> {
    return this.call<VScriptLoadResult>("engine.vscript.load", params);
  }

  vscriptCompile(params: VScriptCompileParams): Promise<VScriptCompileResult> {
    return this.call<VScriptCompileResult>("engine.vscript.compile", params);
  }

  vscriptDecompile(
    params: VScriptDecompileParams,
  ): Promise<VScriptDecompileResult> {
    return this.call<VScriptDecompileResult>("engine.vscript.decompile", params);
  }

  vscriptSave(params: VScriptSaveParams): Promise<VScriptSaveResult> {
    return this.call<VScriptSaveResult>("engine.vscript.save", params);
  }

  vscriptDiagnostics(
    params: VScriptDiagnosticsParams = {},
  ): Promise<VScriptDiagnosticsResult> {
    return this.call<VScriptDiagnosticsResult>("engine.vscript.diagnostics", params);
  }

  audioGraphLoad(params: AudioGraphLoadParams): Promise<AudioGraphLoadResult> {
    return this.call<AudioGraphLoadResult>("engine.audio_graph.load", params);
  }

  audioGraphValidate(
    params: AudioGraphValidateParams,
  ): Promise<AudioGraphValidateResult> {
    return this.call<AudioGraphValidateResult>("engine.audio_graph.validate", params);
  }

  audioGraphSave(params: AudioGraphSaveParams): Promise<AudioGraphSaveResult> {
    return this.call<AudioGraphSaveResult>("engine.audio_graph.save", params);
  }

  audioGraphPreview(
    params: AudioGraphPreviewParams,
  ): Promise<AudioGraphPreviewResult> {
    return this.call<AudioGraphPreviewResult>("engine.audio_graph.preview", params);
  }

  audioGraphSetParam(
    params: AudioGraphSetParamParams,
  ): Promise<AudioGraphSetParamResult> {
    return this.call<AudioGraphSetParamResult>("engine.audio_graph.set_param", params);
  }

  vfxLoad(params: VfxLoadParams): Promise<VfxLoadResult> {
    return this.call<VfxLoadResult>("engine.vfx.load", params);
  }

  vfxValidate(params: VfxValidateParams): Promise<VfxValidateResult> {
    return this.call<VfxValidateResult>("engine.vfx.validate", params);
  }

  vfxSave(params: VfxSaveParams): Promise<VfxSaveResult> {
    return this.call<VfxSaveResult>("engine.vfx.save", params);
  }

  vfxPreview(params: VfxPreviewParams): Promise<VfxPreviewResult> {
    return this.call<VfxPreviewResult>("engine.vfx.preview", params);
  }

  vfxStats(): Promise<VfxStatsResult> {
    return this.call<VfxStatsResult>("engine.vfx.stats");
  }

  vfxBurst(params: VfxBurstParams = {}): Promise<VfxBurstResult> {
    return this.call<VfxBurstResult>("engine.vfx.burst", params);
  }

  focusCamera(params: {
    guid?: string;
    position?: [number, number, number];
    distance?: number;
  } = {}): Promise<{ focus: [number, number, number]; distance: number }> {
    return this.call<{ focus: [number, number, number]; distance: number }>(
      "engine.camera.focus",
      params,
    );
  }

  terrainCreate(params: {
    relative_path: string;
    rows?: number;
    columns?: number;
    size?: [number, number];
    rolling_hills_amplitude?: number | null;
    spawn_entity?: boolean;
    name?: string;
  }): Promise<{ record: AssetRecord; entity_guid: string | null }> {
    return this.call("engine.terrain.create", params);
  }

  terrainInspect(entityGuid: string): Promise<TerrainInspectResult> {
    return this.call("engine.terrain.inspect", { entity_guid: entityGuid });
  }

  terrainUpdateLayers(
    entityGuid: string,
    layers: TerrainLayer[],
    heightScale?: number,
    size?: [number, number],
    sourceIndices?: Array<number | null>,
  ): Promise<{ ok: boolean; geometry_changed: boolean }> {
    return this.call("engine.terrain.update_layers", {
      entity_guid: entityGuid,
      layers,
      ...(sourceIndices !== undefined ? { source_indices: sourceIndices } : {}),
      ...(heightScale !== undefined ? { height_scale: heightScale } : {}),
      ...(size !== undefined ? { size } : {}),
    });
  }

  terrainGenerate(
    entityGuid: string,
    action:
      | { kind: "flat"; height: number }
      | { kind: "rolling_hills"; amplitude: number }
      | { kind: "auto_paint" },
    resnapFoliage = true,
  ): Promise<{ ok: boolean }> {
    return this.call("engine.terrain.generate", {
      entity_guid: entityGuid,
      action,
      resnap_foliage: resnapFoliage,
    });
  }

  terrainUndo(entityGuid: string): Promise<{ applied: boolean }> {
    return this.call("engine.terrain.undo", { entity_guid: entityGuid });
  }

  terrainRedo(entityGuid: string): Promise<{ applied: boolean }> {
    return this.call("engine.terrain.redo", { entity_guid: entityGuid });
  }

  terrainSave(entityGuid: string): Promise<{ saved: boolean; record: AssetRecord }> {
    return this.call("engine.terrain.save", { entity_guid: entityGuid });
  }

  terrainToolState(params?: {
    target?: EditorBrushTarget;
    target_entity?: string | null;
    terrain_brush?: TerrainBrushParams;
    foliage_brush?: FoliageBrushParams;
    auto_resnap_foliage?: boolean;
  }): Promise<TerrainToolStatePayload> {
    return this.call("engine.terrain.tool_state", params ?? null);
  }

  foliageCreate(params: {
    relative_path: string;
    spawn_entity?: boolean;
    terrain_entity?: string | null;
    name?: string;
  }): Promise<{ record: AssetRecord; entity_guid: string | null }> {
    return this.call("engine.foliage.create", params);
  }

  foliageInspect(entityGuid: string): Promise<FoliageInspectResult> {
    return this.call("engine.foliage.inspect", { entity_guid: entityGuid });
  }

  foliageUpdateSpecies(
    entityGuid: string,
    species: FoliageSpecies[],
    sourceIndices?: Array<number | null>,
  ): Promise<{ ok: boolean }> {
    return this.call("engine.foliage.update_species", {
      entity_guid: entityGuid,
      species,
      ...(sourceIndices !== undefined ? { source_indices: sourceIndices } : {}),
    });
  }

  foliageScatter(params: {
    entity_guid: string;
    species_index: number;
    target_count: number;
    seed?: number;
    clear_existing_species?: boolean;
  }): Promise<{ placed: number; total_instances: number }> {
    return this.call("engine.foliage.scatter", params);
  }

  foliageResnap(entityGuid: string): Promise<{ updated: number }> {
    return this.call("engine.foliage.resnap", { entity_guid: entityGuid });
  }

  foliageClear(
    entityGuid: string,
    speciesIndex?: number | null,
  ): Promise<{ removed: number }> {
    return this.call("engine.foliage.clear", {
      entity_guid: entityGuid,
      ...(speciesIndex !== undefined ? { species_index: speciesIndex } : {}),
    });
  }

  foliageUndo(entityGuid: string): Promise<{ applied: boolean }> {
    return this.call("engine.foliage.undo", { entity_guid: entityGuid });
  }

  foliageRedo(entityGuid: string): Promise<{ applied: boolean }> {
    return this.call("engine.foliage.redo", { entity_guid: entityGuid });
  }

  foliageSave(entityGuid: string): Promise<{ saved: boolean; record: AssetRecord }> {
    return this.call("engine.foliage.save", { entity_guid: entityGuid });
  }

  netStatus(): Promise<NetStatusPayload> {
    return this.call("engine.net.status", null);
  }

  netConfigure(params: {
    conditioner?: ConditionerConfig;
    draw_gizmos?: boolean;
    draw_relevancy?: boolean;
    draw_reconciliation?: boolean;
    pie_loopback_clients?: number;
    role_override?: NetRole | null;
  }): Promise<NetStatusPayload> {
    return this.call("engine.net.configure", params);
  }

  netSendRpc(params: {
    name: string;
    target?: string;
    entity_guid?: string;
    entity_net_id?: number | string;
    payload?: Array<{ kind: string; value: unknown }>;
    unreliable?: boolean;
  }): Promise<{ queued: boolean; name: string }> {
    return this.call("engine.net.send_rpc", params);
  }

  netAssetGet(params: { uuid?: string; path?: string }): Promise<NetAssetPayload> {
    return this.call("engine.net.asset.get", params);
  }

  netAssetSave(params: {
    uuid?: string;
    path?: string;
    config: NetConfigAsset;
  }): Promise<NetAssetPayload> {
    return this.call("engine.net.asset.save", params);
  }

  netAssetCreate(params: { path: string; name?: string }): Promise<NetAssetPayload> {
    return this.call("engine.net.asset.create", params);
  }
}
