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
  constructor(
    public readonly method: string,
    public readonly code: number,
    public readonly rpcMessage: string,
    public readonly data?: unknown,
  ) {
    super(`BRP '${method}' error (${code}): ${rpcMessage}`);
    this.name = "BrpRpcError";
  }
}

interface JsonRpcResponse<T> {
  jsonrpc: string;
  id: number;
  result?: T;
  error?: JsonRpcErrorPayload;
}

export class BrpClient {
  private nextId = 1;

  constructor(private readonly baseUrl: string) {}

  async call<T>(method: string, params?: unknown): Promise<T> {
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

  getRegistrySchema(): Promise<BrpRegistrySchema> {
    return this.call<BrpRegistrySchema>("registry.schema");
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
  ): Promise<BrpGetComponentsResponse> {
    return this.call<BrpGetComponentsResponse>("world.get_components", {
      entity: entityBits,
      components,
      strict,
    });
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

  getAssetThumbnail(uuid: string): Promise<AssetThumbnailResult> {
    return this.call<AssetThumbnailResult>("engine.asset.thumbnail", { uuid });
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
}
