import test from "node:test";
import assert from "node:assert/strict";
import {
  DEFAULT_TERRAIN_BRUSH,
  FOLIAGE_COMPONENT_TYPE,
  TERRAIN_COMPONENT_TYPE,
  clampTerrainBrush,
  createDefaultFoliageSpecies,
  createDefaultTerrainLayer,
  foliageMeshKindTag,
  formatBrushBanner,
  hexToRgba,
  rgbaToHex,
  validateFoliageSpeciesDraft,
} from "../src/lib/terrainFoliage.ts";
import { buildDefaultValueForType } from "../src/lib/schemaDefaults.ts";

test("Terrain and Foliage have curated component defaults", () => {
  assert.deepEqual(buildDefaultValueForType(TERRAIN_COMPONENT_TYPE, null), {
    asset: null,
    generate_collider: true,
    cast_shadows: true,
  });
  assert.deepEqual(buildDefaultValueForType(FOLIAGE_COMPONENT_TYPE, null), {
    asset: null,
    terrain_entity: null,
    density_scale: 1.0,
    wind_scale: 1.0,
  });
});

test("rgbaToHex and hexToRgba round-trip colors safely", () => {
  assert.equal(rgbaToHex([0.5, 1.0, 0.0, 1.0]), "#80ff00");
  const parsed = hexToRgba("#336699", 0.75);
  assert.ok(Math.abs(parsed[0] - 0.2) < 1e-3);
  assert.ok(Math.abs(parsed[1] - 0.4) < 1e-3);
  assert.ok(Math.abs(parsed[2] - 0.6) < 1e-3);
  assert.equal(parsed[3], 0.75);
  assert.deepEqual(hexToRgba("invalid"), [1, 1, 1, 1]);
});

test("clampTerrainBrush enforces valid radius, strength, and active layer bounds", () => {
  const clampedBlend = clampTerrainBrush(
    {
      ...DEFAULT_TERRAIN_BRUSH,
      mode: "paint_layer",
      radius: -5,
      strength: 99,
      layer_index: 9,
      noise_scale: 0,
      noise_seed: -4,
    },
    2,
  );
  assert.equal(clampedBlend.radius, 0.25);
  assert.equal(clampedBlend.strength, 1.0);
  assert.equal(clampedBlend.layer_index, 1);
  assert.equal(clampedBlend.noise_scale, 0.01);
  assert.equal(clampedBlend.noise_seed, 0);

  const clampedRaise = clampTerrainBrush(
    {
      ...DEFAULT_TERRAIN_BRUSH,
      mode: "raise",
      strength: 99,
    },
    4,
  );
  assert.equal(clampedRaise.strength, 20);
});

test("validateFoliageSpeciesDraft rejects GltfMesh with empty asset UUID", () => {
  const bad = createDefaultFoliageSpecies("Oak");
  bad.mesh = { GltfMesh: { asset: "", mesh_label: null } };
  assert.ok(validateFoliageSpeciesDraft([bad]) !== null);

  const good = createDefaultFoliageSpecies("Pine");
  good.mesh = { GltfMesh: { asset: "ed200000-0000-4000-8000-000000000099", mesh_label: "Mesh0/Primitive0" } };
  assert.equal(validateFoliageSpeciesDraft([good]), null);
});

test("layer/species factories and viewport brush banner formatting", () => {
  const rock = createDefaultTerrainLayer(2);
  assert.equal(rock.name, "Rock");
  const sp = createDefaultFoliageSpecies("Fern");
  assert.equal(sp.name, "Fern");
  assert.equal(foliageMeshKindTag(sp.mesh), "GrassClump");
  assert.equal(
    foliageMeshKindTag({ GltfMesh: { asset: "abc", mesh_label: null } }),
    "GltfMesh",
  );

  assert.equal(formatBrushBanner(null), null);
  const banner = formatBrushBanner({
    target: "terrain",
    target_entity: "guid-1",
    terrain_brush: { ...DEFAULT_TERRAIN_BRUSH, mode: "paint_layer", layer_index: 2, radius: 5 },
    foliage_brush: {
      mode: "paint",
      species_index: 0,
      radius: 4,
      density: 8,
      erase_all_species: false,
      seed: 1,
      max_total_instances: 32768,
    },
    auto_resnap_foliage: true,
    active: true,
  });
  assert.ok(banner && banner.includes("Paint Layer (Layer 2)") && banner.includes("r=5.0"));
});
