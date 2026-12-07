import test from "node:test";
import assert from "node:assert/strict";
import {
  clampMenuPosition,
  filterMenuSections,
  findNextEnabledIndex,
} from "../src/lib/contextMenu.ts";
import { buildCreatableObjectPath } from "../src/lib/objectNaming.ts";
import {
  canSwitchCameraDimension,
  normalizeWorldMode,
  resolveProjectDisplayName,
  resolveProjectWorldMode,
} from "../src/lib/projectMode.ts";
import {
  filterVimCommands,
  mapFlyKeyToNavCode,
  normalizeVimKey,
  parseVimCommand,
  resolveLeaderChord,
  resolvePaletteSubmission,
} from "../src/lib/vimMode.ts";

test("clampMenuPosition prevents clipping in narrow Outliner and near viewport edges", () => {
  // Narrow Outliner Add button near left edge: dropdown must stay inside viewport.
  const outlinerAdd = clampMenuPosition(
    {
      x: 130,
      y: 78,
      alignRight: false,
      anchorRect: { left: 130, top: 44, right: 182, bottom: 74, width: 52, height: 30 },
    },
    { width: 260, estimatedHeight: 420 },
    { width: 1280, height: 720 },
    8,
  );
  assert.ok(outlinerAdd.left >= 8);
  assert.ok(outlinerAdd.left + 260 <= 1272);
  assert.equal(outlinerAdd.top, 78);
  assert.ok(outlinerAdd.maxHeight >= 300);

  // Right-click context menu near bottom-right corner flips cleanly inside bounds.
  const bottomRight = clampMenuPosition(
    { x: 1260, y: 700 },
    { width: 265, estimatedHeight: 360 },
    { width: 1280, height: 720 },
    8,
  );
  assert.ok(bottomRight.left >= 8);
  assert.ok(bottomRight.left + bottomRight.width <= 1272);
  assert.ok(bottomRight.top >= 8);
  assert.ok(bottomRight.top + bottomRight.maxHeight <= 712);
  assert.ok(bottomRight.top < 700);

  // Tight/tiny viewport never overflows horizontally or vertically.
  const tiny = clampMenuPosition(
    { x: 210, y: 140 },
    { width: 265, estimatedHeight: 400 },
    { width: 220, height: 150 },
    8,
  );
  assert.ok(tiny.left >= 8);
  assert.ok(tiny.left + tiny.width <= 212);
  assert.ok(tiny.top >= 8);
  assert.ok(tiny.top + tiny.maxHeight <= 142);

  // Button-anchored menu near bottom edge of a short viewport still stays inside bounds.
  const shortAnchor = clampMenuPosition(
    {
      x: 100,
      y: 120,
      anchorRect: { left: 100, top: 90, right: 150, bottom: 118, width: 50, height: 28 },
    },
    { width: 260, estimatedHeight: 360 },
    { width: 300, height: 160 },
    8,
  );
  assert.ok(shortAnchor.left >= 8);
  assert.ok(shortAnchor.left + shortAnchor.width <= 292);
  assert.ok(shortAnchor.top >= 8);
  assert.ok(shortAnchor.top + shortAnchor.maxHeight <= 152);
});

test("filterMenuSections prunes empty groups and findNextEnabledIndex skips disabled items", () => {
  const sections = [
    {
      id: "create",
      label: "Create Asset",
      items: [
        { id: "m", label: "3D Model", keywords: "blender glb", onSelect: () => {} },
        { id: "v", label: "VFX Particle Effect", disabled: true, onSelect: () => {} },
        { id: "a", label: "Audio DSP Graph", onSelect: () => {} },
      ],
    },
    {
      id: "other",
      label: "Tools",
      items: [{ id: "r", label: "Rescan", onSelect: () => {} }],
    },
  ];

  const onlyBlender = filterMenuSections(sections, "blender");
  assert.equal(onlyBlender.length, 1);
  assert.equal(onlyBlender[0].items.length, 1);
  assert.equal(onlyBlender[0].items[0].id, "m");

  const items = sections[0].items;
  assert.equal(findNextEnabledIndex(items, 0, 1), 2);
  assert.equal(findNextEnabledIndex(items, 2, 1), 0);
  assert.equal(findNextEnabledIndex(items, 2, -1), 0);
  assert.equal(findNextEnabledIndex([{ disabled: true }], 0, 1), -1);
});

test("buildCreatableObjectPath validates model, vfx, audio, script, and folder names", () => {
  assert.deepEqual(buildCreatableObjectPath("model", "hero_sword", ""), {
    ok: true,
    relativePath: "hero_sword.glb",
  });
  assert.deepEqual(buildCreatableObjectPath("model", "crate.glb", "props"), {
    ok: true,
    relativePath: "props/crate.glb",
  });
  assert.equal(buildCreatableObjectPath("model", "../escape", "").ok, false);
  assert.equal(buildCreatableObjectPath("model", "bad/name", "").ok, false);

  assert.deepEqual(buildCreatableObjectPath("vfx", "fire_burst", ""), {
    ok: true,
    relativePath: "vfx/fire_burst.vfx.ron",
  });
  assert.deepEqual(buildCreatableObjectPath("vfx", "sparks.vfx.ron", "fx"), {
    ok: true,
    relativePath: "fx/sparks.vfx.ron",
  });
  assert.equal(buildCreatableObjectPath("vfx", "../bad", "").ok, false);

  assert.deepEqual(buildCreatableObjectPath("audio_graph", "ambient", ""), {
    ok: true,
    relativePath: "audio/ambient.agraph.ron",
  });
  assert.deepEqual(buildCreatableObjectPath("visual_script", "enemy_ai", "gameplay"), {
    ok: true,
    relativePath: "gameplay/enemy_ai.rhai",
  });
  assert.deepEqual(buildCreatableObjectPath("folder", "characters/heroes", "models"), {
    ok: true,
    relativePath: "models/characters/heroes",
  });
  assert.equal(buildCreatableObjectPath("folder", "../outside", "").ok, false);
});

test("parseVimCommand parses create, spawn, camera, panel, and scene ex-commands", () => {
  assert.deepEqual(parseVimCommand(":model hero"), { kind: "create_model", name: "hero" });
  assert.deepEqual(parseVimCommand("vfx sparks"), { kind: "create_vfx", name: "sparks" });
  assert.deepEqual(parseVimCommand(":audio"), { kind: "create_audio", name: undefined });
  assert.deepEqual(parseVimCommand(":script player"), { kind: "create_script", name: "player" });
  assert.deepEqual(parseVimCommand(":mkdir props/trees"), { kind: "create_folder", name: "props/trees" });
  assert.deepEqual(parseVimCommand(":tilemap"), { kind: "create_tilemap" });
  assert.deepEqual(parseVimCommand(":spawn point_light Key Light"), {
    kind: "spawn_preset",
    preset: "point_light",
    name: "Key Light",
  });
  assert.deepEqual(parseVimCommand(":spawn vfx_emitter"), {
    kind: "spawn_preset",
    preset: "vfx_emitter",
    name: undefined,
  });
  assert.deepEqual(parseVimCommand(":w"), { kind: "save_scene" });
  assert.deepEqual(parseVimCommand(":fly"), { kind: "enter_fly" });
  assert.deepEqual(parseVimCommand(":focus"), { kind: "focus_camera" });
  assert.deepEqual(parseVimCommand(":rename Hero"), { kind: "rename_entity", name: "Hero" });
  assert.deepEqual(parseVimCommand(":3d"), { kind: "camera_mode", mode: "3d" });
  assert.deepEqual(parseVimCommand(":2d"), { kind: "camera_mode", mode: "2d" });
  assert.deepEqual(parseVimCommand(":bd"), { kind: "tab_close" });
  assert.deepEqual(parseVimCommand(":nonexistent"), { kind: "unknown", raw: "nonexistent" });
  assert.equal(parseVimCommand("   "), null);
});

test("Vim leader chords, fuzzy ranking, FLY key mapping, and Russian layout fallback work cleanly", () => {
  const createPrefix = resolveLeaderChord(["c"]);
  assert.equal(createPrefix.kind, "prefix");
  assert.ok(createPrefix.options.some((o) => o.key === "v"));

  assert.deepEqual(resolveLeaderChord(["c", "m"]), {
    kind: "matched",
    command: { kind: "create_model" },
  });
  assert.deepEqual(resolveLeaderChord(["c", "v"]), {
    kind: "matched",
    command: { kind: "create_vfx" },
  });
  assert.deepEqual(resolveLeaderChord(["c", "a"]), {
    kind: "matched",
    command: { kind: "create_audio" },
  });
  assert.deepEqual(resolveLeaderChord(["f"]), {
    kind: "matched",
    command: { kind: "enter_fly" },
  });
  assert.deepEqual(resolveLeaderChord(["z", "q"]), { kind: "invalid" });

  const vfxMatches = filterVimCommands("vfx");
  assert.equal(vfxMatches[0]?.id, "create_vfx");

  assert.equal(mapFlyKeyToNavCode("KeyW"), "NavFlyForward");
  assert.equal(mapFlyKeyToNavCode("KeyH"), "NavLookLeft");
  assert.equal(mapFlyKeyToNavCode("ArrowRight"), "NavLookRight");
  assert.equal(mapFlyKeyToNavCode("Equal"), "NavZoomIn");
  assert.equal(mapFlyKeyToNavCode("BracketRight"), "NavSpeedUp");

  // Russian layout physical key fallback ensures Vim works without switching OS layout.
  assert.equal(normalizeVimKey({ key: "о", code: "KeyJ", shiftKey: false }), "j");
  assert.equal(normalizeVimKey({ key: "О", code: "KeyJ", shiftKey: true }), "J");
  assert.equal(normalizeVimKey({ key: "Ж", code: "Semicolon", shiftKey: true }), ":");
  assert.equal(normalizeVimKey({ key: ",", code: "Slash", shiftKey: true }), "?");
  assert.equal(normalizeVimKey({ key: ".", code: "Slash", shiftKey: false }), "/");
});

test("resolvePaletteSubmission honors arrow-key selection over raw prefix matches while preserving args", () => {
  const vfxMatches = filterVimCommands("vfx");
  assert.ok(vfxMatches.length >= 2);
  const emitterIdx = vfxMatches.findIndex((c) => c.id === "spawn_vfx_emitter");
  assert.ok(emitterIdx > 0);

  // User typed "vfx" and pressed ArrowDown to highlight Spawn VFX Emitter Entity -> must run that!
  assert.deepEqual(
    resolvePaletteSubmission("vfx", vfxMatches, emitterIdx, true),
    { kind: "spawn_preset", preset: "vfx_emitter", name: undefined },
  );

  // User typed ":vfx sparks" directly without navigating list -> preserves name argument.
  assert.deepEqual(
    resolvePaletteSubmission("vfx sparks", filterVimCommands("vfx sparks"), 0, false),
    { kind: "create_vfx", name: "sparks" },
  );

  // User typed ":spawn point_light Key" directly -> preserves preset and custom name.
  assert.deepEqual(
    resolvePaletteSubmission(
      "spawn point_light Key",
      filterVimCommands("spawn point_light Key"),
      0,
      false,
    ),
    { kind: "spawn_preset", preset: "point_light", name: "Key" },
  );

  // Empty input runs the currently highlighted command.
  const all = filterVimCommands("");
  assert.deepEqual(
    resolvePaletteSubmission("", all, 1, true),
    parseVimCommand(all[1].runCommand),
  );
});

test("clampMenuPosition anchors bottom Content Browser context menu directly above cursor without flying to top", () => {
  // Right-click in bottom Content Browser on 1080p viewport: must anchor bottom edge at y=980.
  const cb1080 = clampMenuPosition(
    { x: 520, y: 980 },
    { width: 265, estimatedHeight: 340 },
    { width: 1920, height: 1080 },
    8,
  );
  assert.equal(cb1080.placement, "above");
  assert.equal(cb1080.bottom, 1080 - 980);
  assert.equal(cb1080.top, 980 - 340);
  assert.equal(cb1080.availableHeight, 980 - 8);
  assert.ok(cb1080.bottom + cb1080.availableHeight <= 1080 - 8);
  assert.ok(cb1080.top + cb1080.maxHeight <= 1080 - 8);

  // Right-click near extreme bottom edge clamps bottom cleanly to margin.
  const nearBottom = clampMenuPosition(
    { x: 400.6, y: 718.4 },
    { width: 265, estimatedHeight: 340 },
    { width: 1280, height: 720 },
    8,
  );
  assert.equal(nearBottom.placement, "above");
  assert.equal(nearBottom.bottom, 8);
  assert.ok(nearBottom.bottom + nearBottom.availableHeight <= 720 - 8);
  assert.ok(nearBottom.top >= 8);
  assert.ok(nearBottom.top + nearBottom.maxHeight <= 720 - 8);
  assert.ok(nearBottom.left + nearBottom.width <= 1280 - 8);

  // Right-click near top edge of bottom Content Browser on 900p viewport:
  // spaceBelow (242) < estHeight (360) and spaceAbove (642) is larger -> flips cleanly above.
  const cbTop900 = clampMenuPosition(
    { x: 480, y: 650 },
    { width: 265, estimatedHeight: 360 },
    { width: 1440, height: 900 },
    8,
  );
  assert.equal(cbTop900.placement, "above");
  assert.equal(cbTop900.bottom, 900 - 650);
  assert.equal(cbTop900.availableHeight, 650 - 8);

  // Right-click in top half (e.g. World Outliner) opens below cursor.
  const outlinerCtx = clampMenuPosition(
    { x: 140, y: 180 },
    { width: 260, estimatedHeight: 340 },
    { width: 1280, height: 720 },
    8,
  );
  assert.equal(outlinerCtx.placement, "below");
  assert.equal(outlinerCtx.bottom, null);
  assert.equal(outlinerCtx.top, 180);
});

test("projectMode helpers restrict 2D/3D switching to hybrid projects and resolve project name cleanly", () => {
  assert.equal(normalizeWorldMode("2d"), "2d");
  assert.equal(normalizeWorldMode(" 3D "), "3d");
  assert.equal(normalizeWorldMode("Hybrid"), "hybrid");
  assert.equal(normalizeWorldMode("invalid"), null);
  assert.equal(normalizeWorldMode(null), null);

  // Hybrid projects allow switching even if an opened scene is currently 3D or 2D.
  assert.equal(canSwitchCameraDimension("hybrid", "3d"), true);
  assert.equal(canSwitchCameraDimension("hybrid", "2d"), true);
  assert.equal(canSwitchCameraDimension("3d", "hybrid"), false);
  assert.equal(canSwitchCameraDimension("2d", "hybrid"), false);
  assert.equal(canSwitchCameraDimension("3d", "3d"), false);
  assert.equal(canSwitchCameraDimension("2d", "2d"), false);

  // Browser dev mode (no Tauri project metadata) falls back to IPC welcome world_mode.
  assert.equal(resolveProjectWorldMode(null, "hybrid"), "hybrid");
  assert.equal(canSwitchCameraDimension(null, "hybrid"), true);
  assert.equal(canSwitchCameraDimension(null, "3d"), false);
  assert.equal(canSwitchCameraDimension(null, null), false);

  // Project display name resolution order.
  assert.equal(resolveProjectDisplayName("My RPG", "Fallback", "Welcome"), "My RPG");
  assert.equal(resolveProjectDisplayName("   ", "Host Project", "Welcome"), "Host Project");
  assert.equal(resolveProjectDisplayName(null, undefined, "Browser Project"), "Browser Project");
  assert.equal(resolveProjectDisplayName(null, "", "  "), "No project loaded");
});
