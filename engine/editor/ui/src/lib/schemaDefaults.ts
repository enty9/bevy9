import type {
  BrpRegistrySchema,
  BrpSchemaRef,
  BrpSchemaType,
} from "../protocol/types";

const HIDDEN_EDITOR_EXACT = new Set<string>([
  "engine_navigation::behavior::BehaviorTrace",
  "engine_navigation::agent::NavAgentState",
  "engine_net::prediction::PredictedKinematics",
  "engine_world::origin::FloatingOriginState",
  "engine_core::guid::EntityGuid",
  "engine_scene::components::MeshPrimitive3d",
  "bevy_pbr::mesh_material::MeshMaterial3d",
  "bevy_pbr::material::MeshMaterial3d",
]);

const PROTECTED_COMPONENTS = new Set<string>([
  "engine_core::guid::EntityGuid",
  "engine_scene::components::SceneEntity",
  "engine_scene::hydration::HydratedGltfModelRoot",
  "engine_scene::hydration::HydratedTilemapTile",
  "engine_scene::prefab::PrefabInstance",
  "engine_scene::prefab::PrefabMember",
]);

const INTERNAL_RUNTIME_EXACT = new Set<string>([
  "engine_core::guid::EntityGuid",
  "engine_scene::components::SceneEntity",
  "engine_scene::hydration::HydratedGltfModelRoot",
  "engine_scene::hydration::HydratedTilemapTile",
  "engine_scene::prefab::PrefabInstance",
  "engine_scene::prefab::PrefabMember",
  "bevy_transform::components::global_transform::GlobalTransform",
  "bevy_transform::components::transform::TransformTreeChanged",
  "bevy_camera::visibility::InheritedVisibility",
  "bevy_camera::visibility::ViewVisibility",
  "bevy_camera::visibility::VisibilityClass",
  "bevy_ecs::hierarchy::ChildOf",
  "bevy_ecs::hierarchy::Children",
  "bevy_mesh::components::Mesh3d",
  "bevy_mesh::components::Mesh2d",
  "bevy_sprite::sprite::Sprite",
  "bevy_camera::camera::Camera",
  "bevy_camera::camera::CameraMainTextureUsages",
  "bevy_camera::camera::RenderTarget",
  "bevy_camera::components::Camera3d",
  "bevy_camera::components::Camera2d",
  "bevy_camera::projection::Projection",
  "bevy_camera::primitives::Frustum",
  "bevy_camera::primitives::CascadesFrusta",
  "bevy_camera::primitives::CubemapFrusta",
  "bevy_camera::visibility::VisibleEntities",
  "bevy_camera::visibility::CascadesVisibleEntities",
  "bevy_camera::visibility::CubemapVisibleEntities",
  "bevy_light::directional_light::DirectionalLight",
  "bevy_light::point_light::PointLight",
  "bevy_light::cascade::CascadeShadowConfig",
  "bevy_light::cascade::Cascades",
  "bevy_picking::Pickable",
  "bevy_picking::hover::Hovered",
  "bevy_picking::hover::PickingInteraction",
]);

const COMPONENT_PRIORITY: Record<string, number> = {
  "bevy_ecs::name::Name": 0,
  "bevy_camera::visibility::Visibility": 1,
  "bevy_transform::components::transform::Transform": 2,
};

const CURATED_DEFAULTS: Record<string, unknown> = {
  "bevy_ecs::name::Name": "Entity",
  "bevy_camera::visibility::Visibility": "Inherited",
  "bevy_transform::components::transform::Transform": {
    translation: [0, 0, 0],
    rotation: [0, 0, 0, 1],
    scale: [1, 1, 1],
  },
  "engine_scene::components::StandardMaterialDesc": {
    base_color: {
      Srgba: { red: 0.8, green: 0.82, blue: 0.86, alpha: 1.0 },
    },
    base_color_texture: null,
    metallic: 0.0,
    perceptual_roughness: 0.5,
    emissive: { red: 0.0, green: 0.0, blue: 0.0, alpha: 1.0 },
  },
  "engine_scene::components::MeshPrimitive2d": {
    Rectangle: { size: [64, 64] },
  },
  "engine_scene::components::ColorMaterialDesc": {
    color: {
      Srgba: { red: 0.24, green: 0.62, blue: 0.96, alpha: 1.0 },
    },
  },
  "engine_scene::components::SpriteDesc": {
    color: {
      Srgba: { red: 0.95, green: 0.55, blue: 0.25, alpha: 1.0 },
    },
    texture: null,
    atlas_index: null,
    custom_size: [64, 64],
    flip_x: false,
    flip_y: false,
  },
  "engine_scene::components::SceneGltfModel": {
    asset: null,
    scene_index: 0,
    scale_multiplier: 1.0,
  },
  "engine_scene::components::SceneTilemap": {
    asset: null,
    tile_scale: 1.0,
  },
  "engine_terrain::components::Terrain": {
    asset: null,
    generate_collider: true,
    cast_shadows: true,
  },
  "engine_terrain::components::Foliage": {
    asset: null,
    terrain_entity: null,
    density_scale: 1.0,
    wind_scale: 1.0,
  },
  "engine_net::components::NetSession": {
    net_config: null,
    auto_start: true,
    role: "ListenServer",
    bind_address: "127.0.0.1:7777",
    connect_address: "127.0.0.1:7777",
    pie_loopback_clients: 1,
  },
  "engine_net::components::Replicated": {
    net_id: 0,
    owner: "Server",
    replicate_transform: true,
    replicate_visibility: true,
    replicate_state: true,
    priority: 100,
    relevancy_radius: 0.0,
    prefab_uuid: null,
  },
  "engine_net::components::ReplicatedState": {
    values: {},
  },
  "engine_net::components::PredictedController": {
    move_speed: 6.0,
    sprint_multiplier: 1.5,
    jump_speed: 8.0,
    gravity: 20.0,
    ground_y: 0.0,
    mode_2d: false,
    reconciliation_threshold: 0.02,
    smoothing_rate: 14.0,
  },
  "engine_net::components::NetworkView": {
    relevancy_scale: 1.0,
  },
  "engine_core::asset_id::AssetUuid": "00000000-0000-0000-0000-000000000000",
  "engine_scene::components::SceneCamera3d": {
    fov_degrees: 45.0,
    active: true,
  },
  "engine_scene::components::SceneCamera2d": {
    scale: 1.0,
    active: true,
  },
  "engine_scene::components::SceneDirectionalLight": {
    color: {
      Srgba: { red: 1.0, green: 1.0, blue: 1.0, alpha: 1.0 },
    },
    illuminance: 10000.0,
    shadows_enabled: true,
  },
  "engine_scene::components::ScenePointLight": {
    color: {
      Srgba: { red: 1.0, green: 1.0, blue: 1.0, alpha: 1.0 },
    },
    intensity: 100000.0,
    range: 20.0,
    shadows_enabled: false,
  },
  "engine_audio::AudioEmitter": {
    clip: null,
    bus: "Sfx",
    space: "Global",
    autoplay: false,
    looping: false,
    streaming: false,
    gain: 1.0,
    gain_variation: 0.0,
    pitch: 1.0,
    pitch_variation: 0.0,
    min_distance: 1.0,
    max_distance: 100.0,
  },
  "engine_audio::AudioListener": {
    enabled: true,
    priority: 0,
  },
  "engine_audio::AudioGraphEmitter": {
    graph_path: "audio/ambient_synth.agraph.ron",
    enabled: true,
    autoplay: true,
    bus: "Sfx",
    space: "Global",
    min_distance: 1.0,
    max_distance: 100.0,
    parameters: {},
  },
  "engine_audio::ReverbVolume": {
    half_extents: [4.0, 3.0, 4.0],
    reverb_send: 0.45,
    room_size: 0.7,
    damping: 0.4,
    low_pass_hz: 12000.0,
    priority: 0,
    space: "Scene3D",
  },
  "engine_physics::RigidBody2D": {
    kind: "Dynamic",
    velocity: [0, 0],
    gravity_scale: 1.0,
    ccd: false,
  },
  "engine_physics::RigidBody3D": {
    kind: "Dynamic",
    velocity: [0, 0, 0],
    gravity_scale: 1.0,
    ccd: false,
  },
  "engine_physics::Collider2D": {
    Cuboid: [16.0, 16.0],
  },
  "engine_physics::Collider3D": {
    Cuboid: [0.5, 0.5, 0.5],
  },
  "engine_physics::PhysicsMaterial": {
    friction: 0.5,
    restitution: 0.0,
    density: 1.0,
  },
  "engine_physics::CollisionLayers": {
    memberships: 4294967295,
    filter: 4294967295,
  },
  "engine_physics::CharacterController2D": {
    platformer: true,
    slope_degrees: 45.0,
    ground_snap: 2.0,
  },
  "engine_physics::CharacterController3D": {
    slope_degrees: 45.0,
    step_height: 0.3,
    ground_snap: 0.15,
  },
  "engine_physics::PhysicsJoint2D": {
    target: null,
    kind: "Fixed",
    anchor: [0, 0],
    target_anchor: [0, 0],
  },
  "engine_physics::PhysicsJoint3D": {
    target: null,
    kind: "Fixed",
    anchor: [0, 0, 0],
    target_anchor: [0, 0, 0],
  },
  "engine_scripting::component::ScriptComponent": {
    script: null,
    enabled: true,
    properties: {
      values: {},
    },
  },
  "engine_scripting::component::ScriptProperties": {
    values: {},
  },
  "engine_scripting::component::ScriptPropertyValue": {
    Float: 0.0,
  },
  "bevy_color::color::Color": {
    Srgba: { red: 1.0, green: 1.0, blue: 1.0, alpha: 1.0 },
  },
  "bevy_color::linear_rgba::LinearRgba": {
    red: 1.0,
    green: 1.0,
    blue: 1.0,
    alpha: 1.0,
  },
  "bevy_color::srgba::Srgba": {
    red: 1.0,
    green: 1.0,
    blue: 1.0,
    alpha: 1.0,
  },
  "glam::Vec2": [0, 0],
  "glam::Vec3": [0, 0, 0],
  "glam::DVec3": [0, 0, 0],
  "glam::Vec4": [0, 0, 0, 0],
  "glam::Quat": [0, 0, 0, 1],
  "engine_navigation::NavSurface": { asset: null, show_mesh: true },
  "engine_world::StreamingSource": { partition: null },
  "engine_world::origin::FloatingOrigin": { threshold: 512 },
  "engine_world::origin::OriginPinned": {},
  "engine_navigation::agent::NavAgent": { goal: null, speed: 2, radius: 0.3, snap_height: 1 },
  "engine_navigation::behavior::BehaviorTree": { asset: null, repeat: false },
  "engine_vfx::components::VfxEmitter": {
    effect_uuid: null,
    effect_path: "",
    playing: true,
    looping: true,
    rate_scale: 1.0,
    speed_scale: 1.0,
    size_scale: 1.0,
    seed: 1337,
    prewarm_secs: 0.0,
    play_in_editor: true,
  },
  "engine_vfx::components::Lighting2dSettings": {
    enabled: true,
    ambient_color: { Srgba: { red: 0.14, green: 0.16, blue: 0.24, alpha: 1.0 } },
    ambient_intensity: 0.35,
    shadow_strength: 0.92,
    specular_power: 24.0,
    specular_intensity: 0.35,
    affect_background: false,
  },
  "engine_vfx::components::PointLight2d": {
    enabled: true,
    color: { Srgba: { red: 1.0, green: 0.86, blue: 0.65, alpha: 1.0 } },
    intensity: 1.6,
    radius: 280.0,
    falloff: 1.5,
    height: 48.0,
    cast_shadows: true,
    shadow_softness: 14.0,
  },
  "engine_vfx::components::SpotLight2d": {
    enabled: true,
    color: { Srgba: { red: 0.78, green: 0.9, blue: 1.0, alpha: 1.0 } },
    intensity: 2.2,
    radius: 360.0,
    falloff: 1.2,
    height: 56.0,
    direction_deg: 0.0,
    inner_cone_deg: 20.0,
    outer_cone_deg: 42.0,
    cast_shadows: true,
    shadow_softness: 10.0,
  },
  "engine_vfx::components::DirectionalLight2d": {
    enabled: true,
    color: { Srgba: { red: 0.95, green: 0.96, blue: 1.0, alpha: 1.0 } },
    intensity: 0.7,
    direction: [0.6, -0.8],
    elevation: 0.55,
    cast_shadows: true,
    shadow_softness: 12.0,
    shadow_distance: 480.0,
  },
  "engine_vfx::components::ShadowCaster2d": {
    enabled: true,
    shape: { Box: { half_extents: [32.0, 32.0] } },
    offset: [0.0, 0.0],
    opacity: 1.0,
    self_shadow: false,
  },
  "engine_vfx::components::NormalMap2d": {
    texture: null,
    strength: 1.0,
    flip_y: false,
    size_override: null,
  },
};

const CURATED_VARIANT_DEFAULTS: Record<string, Record<string, unknown>> = {
  "engine_physics::Collider3D": {
    Cuboid: { Cuboid: [0.5, 0.5, 0.5] },
    Ball: { Ball: 0.5 },
    Capsule: { Capsule: [0.5, 0.35] },
    Cylinder: { Cylinder: [0.5, 0.5] },
    ConvexHull: {
      ConvexHull: [
        [-0.5, -0.5, -0.5],
        [0.5, -0.5, -0.5],
        [0.0, -0.5, 0.5],
        [0.0, 0.5, 0.0],
      ],
    },
    TriMesh: {
      TriMesh: {
        vertices: [
          [-0.5, 0.0, -0.5],
          [0.5, 0.0, -0.5],
          [0.5, 0.0, 0.5],
          [-0.5, 0.0, 0.5],
        ],
        indices: [
          [0, 1, 2],
          [0, 2, 3],
        ],
      },
    },
    Heightfield: {
      Heightfield: {
        rows: 2,
        columns: 2,
        heights: [0.0, 0.0, 0.0, 0.0],
        scale: [2.0, 1.0, 2.0],
      },
    },
  },
  "engine_physics::Collider2D": {
    Cuboid: { Cuboid: [32.0, 32.0] },
    Ball: { Ball: 32.0 },
    Capsule: { Capsule: [24.0, 16.0] },
    Segment: { Segment: [[-32.0, 0.0], [32.0, 0.0]] },
    ConvexPolygon: {
      ConvexPolygon: [
        [-32.0, -32.0],
        [32.0, -32.0],
        [0.0, 32.0],
      ],
    },
    Polyline: {
      Polyline: [
        [-48.0, 0.0],
        [0.0, 16.0],
        [48.0, 0.0],
      ],
    },
    TilemapCollider: {
      TilemapCollider: {
        asset: "00000000-0000-0000-0000-000000000000",
        tile_scale: 1.0,
      },
    },
  },
  "engine_vfx::components::ShadowCaster2dShape": {
    Box: { Box: { half_extents: [32.0, 32.0] } },
    Circle: { Circle: { radius: 32.0 } },
    Segment: { Segment: { start: [-32.0, 0.0], end: [32.0, 0.0] } },
  },
};

export function getComponentBadgeCategory(
  typePath: string,
): "Physics" | "Audio" | "Scene" | "Script" | "VFX" | null {
  if (typePath.startsWith("engine_physics::")) {
    return "Physics";
  }
  if (typePath.startsWith("engine_audio::")) {
    return "Audio";
  }
  if (typePath.startsWith("engine_scripting::")) {
    return "Script";
  }
  if (typePath.startsWith("engine_vfx::")) {
    return "VFX";
  }
  if (["components", "sprite_animation", "model_animation"].some(module => typePath.startsWith(`engine_scene::${module}::`))) {
    return "Scene";
  }
  return null;
}

export function extractRefTypePath(refObj: BrpSchemaRef | undefined): string | null {
  if (!refObj) {
    return null;
  }
  const raw = refObj.type?.$ref ?? refObj.$ref;
  if (!raw) {
    return null;
  }
  const prefix = "#/$defs/";
  return raw.startsWith(prefix) ? raw.slice(prefix.length) : raw;
}

export function resolveSchemaRef(
  refObj: BrpSchemaRef | undefined,
  schema: BrpRegistrySchema | null,
): { typePath: string; schemaType?: BrpSchemaType } {
  const typePath = extractRefTypePath(refObj) ?? "";
  return {
    typePath,
    schemaType: typePath && schema ? schema[typePath] : undefined,
  };
}

export function isHiddenEditorComponent(typePath: string): boolean {
  if (HIDDEN_EDITOR_EXACT.has(typePath)) {
    return true;
  }
  return (
    typePath.startsWith("bevy_pbr::mesh_material::MeshMaterial3d<") ||
    typePath.startsWith("bevy_pbr::material::MeshMaterial3d<")
  );
}

export function isProtectedComponent(typePath: string): boolean {
  return PROTECTED_COMPONENTS.has(typePath);
}

export function isComputedRuntimeComponent(typePath: string): boolean {
  if (INTERNAL_RUNTIME_EXACT.has(typePath)) {
    return true;
  }
  return (
    typePath.startsWith("bevy_pbr::mesh_material::MeshMaterial3d<") ||
    typePath.startsWith("bevy_pbr::material::MeshMaterial3d<") ||
    typePath.startsWith("bevy_sprite_render::mesh2d::material::MeshMaterial2d<")
  );
}

export function sortComponentPaths(paths: string[]): string[] {
  const rank = (path: string): number => {
    if (path in COMPONENT_PRIORITY) {
      return COMPONENT_PRIORITY[path];
    }
    if (path.startsWith("engine_scene::")) {
      return 10;
    }
    if (path.startsWith("engine_scripting::")) {
      return 15;
    }
    return 50;
  };
  return [...paths].sort((a, b) => {
    const pa = rank(a);
    const pb = rank(b);
    if (pa !== pb) {
      return pa - pb;
    }
    return a.localeCompare(b);
  });
}

export function shortComponentName(
  typePath: string,
  schema: BrpRegistrySchema | null,
): string {
  const fromSchema = schema?.[typePath]?.shortPath;
  if (fromSchema) {
    return fromSchema;
  }
  const tail = typePath.split("::").pop();
  return tail || typePath;
}

export function buildDefaultValueForType(
  typePath: string,
  schema: BrpRegistrySchema | null,
  depth = 0,
): unknown {
  if (typePath in CURATED_DEFAULTS) {
    return structuredClone(CURATED_DEFAULTS[typePath]);
  }
  if (typePath.startsWith("engine_audio::") && typePath.endsWith("::AudioGraphEmitter")) {
    return structuredClone(CURATED_DEFAULTS["engine_audio::AudioGraphEmitter"]);
  }
  if (typePath.startsWith("engine_audio::") && typePath.endsWith("::ReverbVolume")) {
    return structuredClone(CURATED_DEFAULTS["engine_audio::ReverbVolume"]);
  }
  if (depth > 5) {
    return null;
  }

  if (typePath === "f32" || typePath === "f64") {
    return 0.0;
  }
  if (
    typePath === "u8" ||
    typePath === "u16" ||
    typePath === "u32" ||
    typePath === "u64" ||
    typePath === "usize" ||
    typePath === "i8" ||
    typePath === "i16" ||
    typePath === "i32" ||
    typePath === "i64" ||
    typePath === "isize"
  ) {
    return 0;
  }
  if (typePath === "bool") {
    return false;
  }
  if (
    typePath === "alloc::string::String" ||
    typePath === "std::string::String" ||
    typePath === "&str"
  ) {
    return "";
  }
  if (typePath.startsWith("core::option::Option<")) {
    return null;
  }

  const def = schema?.[typePath];
  if (!def) {
    return {};
  }

  if (def.kind === "Struct") {
    const out: Record<string, unknown> = {};
    const props = def.properties ?? {};
    for (const [fieldName, fieldRef] of Object.entries(props)) {
      const childPath = extractRefTypePath(fieldRef);
      out[fieldName] = childPath
        ? buildDefaultValueForType(childPath, schema, depth + 1)
        : null;
    }
    return out;
  }

  if (def.kind === "Enum" && Array.isArray(def.oneOf) && def.oneOf.length > 0) {
    const first = def.oneOf[0];
    if (typeof first === "string") {
      return first;
    }
    return buildDefaultValueForVariant(first, schema, depth + 1);
  }

  if (
    (def.kind === "Tuple" || def.kind === "TupleStruct") &&
    Array.isArray(def.prefixItems)
  ) {
    return def.prefixItems.map((itemRef) => {
      const childPath = extractRefTypePath(itemRef);
      return childPath
        ? buildDefaultValueForType(childPath, schema, depth + 1)
        : null;
    });
  }

  if (def.kind === "List" || def.kind === "Array") {
    return [];
  }

  const scalarType = Array.isArray(def.type) ? def.type[0] : def.type;
  switch (scalarType) {
    case "boolean":
      return false;
    case "number":
    case "integer":
      return 0;
    case "string":
      return "";
    case "array":
      return [];
    case "object":
      return {};
    default:
      return null;
  }
}

export function buildDefaultValueForVariant(
  variant: BrpSchemaType,
  schema: BrpRegistrySchema | null,
  depth = 0,
  parentTypePath?: string,
): unknown {
  const variantName = variant.shortPath ?? "Variant";
  if (parentTypePath && CURATED_VARIANT_DEFAULTS[parentTypePath]?.[variantName]) {
    return structuredClone(CURATED_VARIANT_DEFAULTS[parentTypePath][variantName]);
  }
  if (!variant.kind) {
    return variantName;
  }
  if (variant.kind === "Struct") {
    const fields: Record<string, unknown> = {};
    for (const [fieldName, fieldRef] of Object.entries(variant.properties ?? {})) {
      const childPath = extractRefTypePath(fieldRef);
      fields[fieldName] = childPath
        ? buildDefaultValueForType(childPath, schema, depth + 1)
        : null;
    }
    return { [variantName]: fields };
  }
  if (variant.kind === "Tuple" && Array.isArray(variant.prefixItems)) {
    if (variant.prefixItems.length === 1) {
      const innerPath = extractRefTypePath(variant.prefixItems[0]);
      return {
        [variantName]: innerPath
          ? buildDefaultValueForType(innerPath, schema, depth + 1)
          : null,
      };
    }
    return {
      [variantName]: variant.prefixItems.map((itemRef) => {
        const innerPath = extractRefTypePath(itemRef);
        return innerPath
          ? buildDefaultValueForType(innerPath, schema, depth + 1)
          : null;
      }),
    };
  }
  return variantName;
}
