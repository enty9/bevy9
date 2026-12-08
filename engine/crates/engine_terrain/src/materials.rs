//! Custom `StandardMaterial` extensions for multi-layer PBR Terrain splatting and GPU-instanced Foliage.

use bevy_app::App;
use bevy_asset::{Asset, Assets, Handle};
use bevy_color::{Color, LinearRgba};
use bevy_image::Image;
use bevy_math::Vec4;
use bevy_pbr::{ExtendedMaterial, MaterialExtension, MaterialPlugin, StandardMaterial};
use bevy_reflect::TypePath;
use bevy_render::{
    render_resource::{AsBindGroup, ShaderType},
    RenderApp,
};
use bevy_shader::{Shader, ShaderRef, ValidateShader};
use uuid::Uuid;

use crate::{
    foliage_asset::FoliageSpecies,
    terrain_asset::{TerrainAsset, MAX_TERRAIN_LAYERS},
};

const TERRAIN_SHADER_UUID: Uuid = Uuid::from_u128(0x9b6e_34a1_57f4_4b90_8f11_1a8b_0300_0001);
const FOLIAGE_SHADER_UUID: Uuid = Uuid::from_u128(0x9b6e_34a1_57f4_4b90_8f11_1a8b_0300_0002);
const FOLIAGE_PREPASS_SHADER_UUID: Uuid = Uuid::from_u128(0x9b6e_34a1_57f4_4b90_8f11_1a8b_0300_0003);

/// Concrete PBR material type for rendered terrain chunks.
pub type TerrainPbrMaterial = ExtendedMaterial<StandardMaterial, TerrainMaterialExtension>;

/// Concrete PBR material type for GPU-instanced foliage species.
pub type FoliagePbrMaterial = ExtendedMaterial<StandardMaterial, FoliageMaterialExtension>;

/// Installs embedded WESL shaders and PBR `MaterialPlugin`s when `RenderApp` is present.
pub(crate) fn install_materials(app: &mut App) {
    if let Some(mut shaders) = app.world_mut().get_resource_mut::<Assets<Shader>>() {
        let mut terrain_shader = Shader::from_wesl(
            include_str!("shaders/terrain.wesl"),
            "engine_terrain/terrain.wesl",
        );
        terrain_shader.validate_shader = ValidateShader::Enabled;
        let _ = shaders.insert(TERRAIN_SHADER_UUID, terrain_shader);

        let mut foliage_shader = Shader::from_wesl(
            include_str!("shaders/foliage.wesl"),
            "engine_terrain/foliage.wesl",
        );
        foliage_shader.validate_shader = ValidateShader::Enabled;
        let _ = shaders.insert(FOLIAGE_SHADER_UUID, foliage_shader);

        let mut foliage_prepass = Shader::from_wesl(
            include_str!("shaders/foliage_prepass.wesl"),
            "engine_terrain/foliage_prepass.wesl",
        );
        foliage_prepass.validate_shader = ValidateShader::Enabled;
        let _ = shaders.insert(FOLIAGE_PREPASS_SHADER_UUID, foliage_prepass);
    }

    if app.get_sub_app(RenderApp).is_some() {
        app.add_plugins((
            MaterialPlugin::<TerrainPbrMaterial>::default(),
            MaterialPlugin::<FoliagePbrMaterial>::default(),
        ));
    }
}

/// GPU uniform payload for [`TerrainMaterialExtension`].
#[derive(Debug, Clone, Copy, Default, ShaderType)]
pub struct TerrainMaterialUniform {
    /// Linear RGBA base color / tint per splat layer (`0..4`).
    pub layer_colors: [Vec4; 4],
    /// UV repeat scale packed as `[u0, v0, u1, v1]` and `[u2, v2, u3, v3]`.
    pub layer_uv_scales: [Vec4; 2],
    /// Perceptual roughness for layers `0..4`.
    pub layer_roughness: Vec4,
    /// Metallic factor for layers `0..4`.
    pub layer_metallic: Vec4,
    /// `[columns, rows, layer_count, brush_active_flag]`.
    pub splat_info: Vec4,
    /// `[size_x, size_z, 0.0, 0.0]` in terrain local space.
    pub terrain_size: Vec4,
    /// `[hit_local_x, hit_local_y, hit_local_z, brush_radius]` in terrain local space.
    pub brush_local_pos_radius: Vec4,
    /// Linear RGBA color for the active editor brush ring overlay.
    pub brush_color: Vec4,
}

impl TerrainMaterialUniform {
    /// Builds uniform parameters from a [`TerrainAsset`].
    #[must_use]
    pub fn from_terrain(terrain: &TerrainAsset) -> Self {
        let mut colors = [Vec4::ONE; 4];
        let mut uv_u = [1.0_f32; 4];
        let mut uv_v = [1.0_f32; 4];
        let mut rough = [0.88_f32; 4];
        let mut metal = [0.0_f32; 4];

        for (i, layer) in terrain.layers.iter().take(MAX_TERRAIN_LAYERS).enumerate() {
            let lin = LinearRgba::from(Color::srgba(
                layer.color[0],
                layer.color[1],
                layer.color[2],
                layer.color[3],
            ));
            colors[i] = Vec4::new(lin.red, lin.green, lin.blue, lin.alpha);
            uv_u[i] = layer.uv_scale[0].max(0.01);
            uv_v[i] = layer.uv_scale[1].max(0.01);
            rough[i] = layer.roughness.clamp(0.04, 1.0);
            metal[i] = layer.metallic.clamp(0.0, 1.0);
        }

        Self {
            layer_colors: colors,
            layer_uv_scales: [
                Vec4::new(uv_u[0], uv_v[0], uv_u[1], uv_v[1]),
                Vec4::new(uv_u[2], uv_v[2], uv_u[3], uv_v[3]),
            ],
            layer_roughness: Vec4::from_array(rough),
            layer_metallic: Vec4::from_array(metal),
            splat_info: Vec4::new(
                terrain.columns as f32,
                terrain.rows as f32,
                terrain.layers.len().clamp(1, MAX_TERRAIN_LAYERS) as f32,
                0.0,
            ),
            terrain_size: Vec4::new(terrain.size[0], terrain.size[1], 0.0, 0.0),
            brush_local_pos_radius: Vec4::ZERO,
            brush_color: Vec4::new(0.25, 0.85, 0.55, 0.85),
        }
    }
}

/// Multi-layer PBR splatmap extension over Bevy's [`StandardMaterial`].
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone, Default)]
pub struct TerrainMaterialExtension {
    /// Layer colors, scales, PBR roughness/metallic, and live editor brush overlay parameters.
    #[uniform(100)]
    pub uniform: TerrainMaterialUniform,
    /// `Rgba8Unorm` splatmap texture of size `(columns, rows)`.
    #[texture(101)]
    #[sampler(102)]
    pub splat_texture: Option<Handle<Image>>,
    /// Optional albedo texture for splat layer 0.
    #[texture(103)]
    #[sampler(104)]
    pub layer0_texture: Option<Handle<Image>>,
    /// Optional albedo texture for splat layer 1.
    #[texture(105)]
    #[sampler(106)]
    pub layer1_texture: Option<Handle<Image>>,
    /// Optional albedo texture for splat layer 2.
    #[texture(107)]
    #[sampler(108)]
    pub layer2_texture: Option<Handle<Image>>,
    /// Optional albedo texture for splat layer 3.
    #[texture(109)]
    #[sampler(110)]
    pub layer3_texture: Option<Handle<Image>>,
}

impl MaterialExtension for TerrainMaterialExtension {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Handle(Handle::Uuid(TERRAIN_SHADER_UUID, Default::default()))
    }

    fn deferred_fragment_shader() -> ShaderRef {
        ShaderRef::Handle(Handle::Uuid(TERRAIN_SHADER_UUID, Default::default()))
    }
}

/// GPU uniform payload for [`FoliageMaterialExtension`].
#[derive(Debug, Clone, Copy, Default, ShaderType)]
pub struct FoliageMaterialUniform {
    /// Relative linear color ratio (`variation / base`) blended per-instance via `MeshTag`.
    pub variation_color: Vec4,
    /// `[wind_strength, wind_frequency, elapsed_time, has_variation_flag]`.
    pub wind_params: Vec4,
}

impl FoliageMaterialUniform {
    /// Builds uniform parameters from a [`FoliageSpecies`] and entity-level `wind_scale`.
    #[must_use]
    pub fn from_species(species: &FoliageSpecies, wind_scale: f32) -> Self {
        let base_lin = LinearRgba::from(Color::srgba(
            species.base_color[0],
            species.base_color[1],
            species.base_color[2],
            species.base_color[3],
        ));
        let (variation_color, has_variation) = match species.variation_color {
            Some(var) => {
                let var_lin = LinearRgba::from(Color::srgba(var[0], var[1], var[2], var[3]));
                let ratio = Vec4::new(
                    (var_lin.red / base_lin.red.max(0.02)).clamp(0.0, 4.0),
                    (var_lin.green / base_lin.green.max(0.02)).clamp(0.0, 4.0),
                    (var_lin.blue / base_lin.blue.max(0.02)).clamp(0.0, 4.0),
                    1.0,
                );
                (ratio, 1.0)
            }
            None => (Vec4::ONE, 0.0),
        };

        Self {
            variation_color,
            wind_params: Vec4::new(
                (species.wind_strength * wind_scale.clamp(0.0, 4.0)).max(0.0),
                species.wind_frequency.max(0.0),
                0.0,
                has_variation,
            ),
        }
    }
}

/// GPU-instanced vegetation extension over Bevy's [`StandardMaterial`] with vertex wind sway
/// and `MeshTag`-driven per-instance color variation.
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone, Default)]
pub struct FoliageMaterialExtension {
    /// Wind sway and per-instance tint variation parameters.
    #[uniform(100)]
    pub uniform: FoliageMaterialUniform,
}

impl MaterialExtension for FoliageMaterialExtension {
    fn vertex_shader() -> ShaderRef {
        ShaderRef::Handle(Handle::Uuid(FOLIAGE_SHADER_UUID, Default::default()))
    }

    fn fragment_shader() -> ShaderRef {
        ShaderRef::Handle(Handle::Uuid(FOLIAGE_SHADER_UUID, Default::default()))
    }

    fn deferred_fragment_shader() -> ShaderRef {
        ShaderRef::Handle(Handle::Uuid(FOLIAGE_SHADER_UUID, Default::default()))
    }

    fn prepass_vertex_shader() -> ShaderRef {
        ShaderRef::Handle(Handle::Uuid(FOLIAGE_PREPASS_SHADER_UUID, Default::default()))
    }

    fn deferred_vertex_shader() -> ShaderRef {
        ShaderRef::Handle(Handle::Uuid(FOLIAGE_PREPASS_SHADER_UUID, Default::default()))
    }
}

/// Packs per-instance `color_tint` (`0.0..=1.0`) and `wind_phase` (`0.0..=1.0`) into a `MeshTag`.
#[inline]
#[must_use]
pub fn pack_foliage_tag(color_tint: f32, wind_phase: f32) -> u32 {
    let tint_byte = (color_tint.clamp(0.0, 1.0) * 255.0).round() as u32;
    let phase_byte = (wind_phase.rem_euclid(1.0) * 255.0).round() as u32;
    (tint_byte & 0xFF) | ((phase_byte & 0xFF) << 8)
}
