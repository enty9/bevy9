use bevy_app::{App, PostStartup, Update};
use bevy_asset::{Asset, AssetServer, Assets, Handle};
use bevy_ecs::{
    change_detection::{DetectChanges, Ref},
    component::Component,
    entity::Entity,
    lifecycle::HookContext,
    query::{Or, With},
    schedule::IntoScheduleConfigs,
    system::{Commands, Query, Res, ResMut, SystemParam},
    world::DeferredWorld,
};
use bevy_image::Image;
use bevy_material::OpaqueRendererMethod;
use bevy_mesh::MeshVertexBufferLayoutRef;
use bevy_pbr::{
    ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline,
    MaterialPlugin, MeshMaterial3d, StandardMaterial,
};
use bevy_reflect::TypePath;
use bevy_render::{
    render_resource::{AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError},
    RenderApp,
};
use bevy_shader::{Shader, ShaderDefVal, ValidateShader};
use bevy_sprite_render::{
    AlphaMode2d, ColorMaterial, Material2d, Material2dKey, Material2dPipeline, Material2dPlugin,
    MaterialExtension2d, MeshMaterial2d, SpriteMaterial, SpriteMaterialPlugin,
};
use engine_assets::{load_image_by_uuid, SharedAssetRegistry};
use engine_core::AssetUuid;

use super::{CompiledMaterial, MaterialDomain, MaterialGraph};

#[cfg(test)]
mod tests;
use crate::{
    components::{
        ColorMaterialDesc, MeshPrimitive2d, MeshPrimitive3d, SpriteDesc, StandardMaterialDesc,
    },
    serialization::SceneSerializationFilter,
    SceneHydrationSystems,
};

pub(crate) fn install(app: &mut App) {
    app.register_type::<MaterialGraph>();
    app.world_mut()
        .get_resource_or_init::<SceneSerializationFilter>()
        .allow::<MaterialGraph>();
    if app.get_sub_app(RenderApp).is_some() {
        app.add_plugins((
            MaterialPlugin::<GraphPbr>::default(),
            Material2dPlugin::<GraphBindings<false>>::default(),
            SpriteMaterialPlugin::<GraphBindings<true>>::default(),
        ));
    }
    app.add_systems(PostStartup, sync_materials.after(SceneHydrationSystems))
        .add_systems(Update, sync_materials.after(SceneHydrationSystems));
}

// Non-bindless extension bindings, placed beyond StandardMaterial's binding range.
// Keep in sync with the compiler's texture slot layout.
#[derive(Asset, TypePath, AsBindGroup, Clone)]
#[bind_group_data(GraphShaderKey)]
struct GraphBindings<const SPRITE: bool> {
    shader: AssetUuid,
    masked: bool,
    #[texture(100)]
    #[sampler(101)]
    image_a: Option<Handle<Image>>,
    #[texture(102)]
    #[sampler(103)]
    image_b: Option<Handle<Image>>,
    #[texture(104)]
    #[sampler(105)]
    image_c: Option<Handle<Image>>,
    #[texture(106)]
    #[sampler(107)]
    image_d: Option<Handle<Image>>,
}

impl<const SPRITE: bool> GraphBindings<SPRITE> {
    fn new(
        shader: AssetUuid,
        masked: bool,
        [image_a, image_b, image_c, image_d]: [Option<Handle<Image>>; 4],
    ) -> Self {
        Self {
            shader,
            masked,
            image_a,
            image_b,
            image_c,
            image_d,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct GraphShaderKey(AssetUuid);

impl<const SPRITE: bool> From<&GraphBindings<SPRITE>> for GraphShaderKey {
    fn from(material: &GraphBindings<SPRITE>) -> Self {
        Self(material.shader)
    }
}

impl GraphShaderKey {
    fn handle(self) -> Handle<Shader> {
        Handle::Uuid(self.0.as_uuid(), Default::default())
    }
}

type GraphPbr = ExtendedMaterial<StandardMaterial, GraphBindings<false>>;
type Graph2d = MeshMaterial2d<GraphBindings<false>>;
type GraphSprite = SpriteMaterial<GraphBindings<true>>;

impl MaterialExtension for GraphBindings<false> {
    fn specialize(
        _: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if let Some(fragment) = &mut descriptor.fragment
            && !fragment
                .shader_defs
                .contains(&ShaderDefVal::from("PREPASS_PIPELINE"))
        {
            // Prepass/shadow pipelines use the base material shaders.
            fragment.shader = key.bind_group_data.handle();
        }
        Ok(())
    }
}

impl Material2d for GraphBindings<false> {
    fn alpha_mode(&self) -> AlphaMode2d {
        if self.masked {
            AlphaMode2d::Mask(0.5)
        } else {
            AlphaMode2d::Blend
        }
    }

    fn specialize(
        _: &Material2dPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        key: Material2dKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if let Some(fragment) = &mut descriptor.fragment {
            fragment.shader = key.bind_group_data.handle();
        }
        Ok(())
    }
}

impl MaterialExtension2d for GraphBindings<true> {
    fn specialize(
        _: &Material2dPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        key: Material2dKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if let Some(fragment) = &mut descriptor.fragment {
            fragment.shader = key.bind_group_data.handle();
        }
        Ok(())
    }
}

#[derive(Component, Clone)]
#[component(on_remove = remove_shader)]
struct AppliedGraph {
    shader: AssetUuid,
    domain: MaterialDomain,
    standard: Option<MeshMaterial3d<StandardMaterial>>,
    color: Option<MeshMaterial2d<ColorMaterial>>,
}

fn remove_shader(mut world: DeferredWorld, HookContext { entity, .. }: HookContext) {
    if let Some(id) = world.get::<AppliedGraph>(entity).map(|graph| graph.shader)
        && let Some(mut shaders) = world.get_resource_mut::<Assets<Shader>>()
    {
        shaders.remove(id.as_uuid());
    }
}

type GraphEntities<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Option<Ref<'static, MaterialGraph>>,
        Option<&'static AppliedGraph>,
        Option<Ref<'static, MeshPrimitive3d>>,
        Option<Ref<'static, MeshPrimitive2d>>,
        Option<Ref<'static, SpriteDesc>>,
        Option<&'static StandardMaterialDesc>,
        Option<&'static ColorMaterialDesc>,
        Option<&'static MeshMaterial3d<StandardMaterial>>,
        Option<&'static MeshMaterial2d<ColorMaterial>>,
    ),
    Or<(With<MaterialGraph>, With<AppliedGraph>)>,
>;

#[derive(SystemParam)]
struct GraphMaterialAssets<'w> {
    shaders: Option<ResMut<'w, Assets<Shader>>>,
    pbr: Option<ResMut<'w, Assets<GraphPbr>>>,
    unlit: Option<ResMut<'w, Assets<GraphBindings<false>>>>,
    sprite: Option<ResMut<'w, Assets<GraphBindings<true>>>>,
}

fn sync_materials(
    mut commands: Commands,
    entities: GraphEntities,
    assets: GraphMaterialAssets,
    registry: Option<Res<SharedAssetRegistry>>,
    server: Option<Res<AssetServer>>,
) {
    let (
        Some(mut shaders),
        Some(mut pbr_materials),
        Some(mut unlit_materials),
        Some(mut sprite_materials),
    ) = (assets.shaders, assets.pbr, assets.unlit, assets.sprite)
    else {
        return;
    };

    for (entity, graph, previous, mesh3d, mesh2d, sprite, desc3d, desc2d, standard, color) in
        &entities
    {
        let compatible = |domain| match domain {
            MaterialDomain::Pbr => mesh3d.is_some(),
            MaterialDomain::Sprite => sprite.is_some(),
            _ => mesh2d.is_some() && sprite.is_none(),
        };
        let mut target = commands.entity(entity);
        let mut applied = previous.cloned();
        let needs_update = graph.as_ref().is_some_and(|graph| {
            compatible(graph.domain)
                && (graph.is_changed()
                    || mesh3d.as_ref().is_some_and(|mesh| mesh.is_added())
                    || mesh2d.as_ref().is_some_and(|mesh| mesh.is_added())
                    || sprite.as_ref().is_some_and(|sprite| sprite.is_added()))
        });
        if let Some(graph) = graph.as_ref().filter(|_| needs_update) {
            let result = graph
                .compile()
                .map_err(|err| err.to_string())
                .and_then(|compiled| {
                    let mut images = [None, None, None, None];
                    for (slot, &id) in compiled.textures.iter().enumerate() {
                        images[slot] = Some(
                            registry
                                .as_deref()
                                .zip(server.as_deref())
                                .filter(|(registry, _)| registry.image_settings(id).is_some())
                                .and_then(|(registry, server)| {
                                    load_image_by_uuid(id, registry, server)
                                })
                                .ok_or_else(|| format!("Image {id} not found"))?,
                        );
                    }
                    Ok((compiled, images))
                });
            match result {
                Ok((CompiledMaterial { wesl, .. }, images)) => {
                    let mut shader = Shader::from_wesl(
                        wesl,
                        format!("generated/material_{}.wesl", entity.to_bits()),
                    );
                    shader.validate_shader = ValidateShader::Enabled;
                    // Reuse the shader asset so live edits invalidate the existing shader pipelines.
                    let id = match previous {
                        Some(p) if p.domain == graph.domain => p.shader,
                        Some(p) => {
                            shaders.remove(p.shader.as_uuid());
                            AssetUuid::new()
                        }
                        None => AssetUuid::new(),
                    };
                    shaders
                        .insert(id.as_uuid(), shader)
                        .expect("UUID insertion cannot fail");
                    match graph.domain {
                        MaterialDomain::Pbr => {
                            target.remove::<(Graph2d, GraphSprite)>();
                            target.insert(MeshMaterial3d(pbr_materials.add(GraphPbr {
                                base: StandardMaterial {
                                    opaque_render_method: OpaqueRendererMethod::Forward,
                                    ..Default::default()
                                },
                                extension: GraphBindings::new(id, false, images),
                            })));
                        }
                        MaterialDomain::Sprite => {
                            target.remove::<(MeshMaterial3d<GraphPbr>, Graph2d)>();
                            target.insert(SpriteMaterial(
                                sprite_materials.add(GraphBindings::new(id, false, images)),
                            ));
                        }
                        MaterialDomain::Unlit | MaterialDomain::Mask => {
                            target.remove::<(MeshMaterial3d<GraphPbr>, GraphSprite)>();
                            target.insert(MeshMaterial2d(unlit_materials.add(GraphBindings::new(
                                id,
                                graph.domain == MaterialDomain::Mask,
                                images,
                            ))));
                        }
                    }
                    applied = Some(AppliedGraph {
                        shader: id,
                        domain: graph.domain,
                        standard: applied.as_ref().and_then(|p| p.standard.clone()),
                        color: applied.as_ref().and_then(|p| p.color.clone()),
                    });
                }
                Err(err) => tracing::warn!(?entity, "Material graph: {err}"),
            }
        }

        let Some(mut applied) = applied else { continue };
        if graph.as_ref().is_none_or(|graph| !compatible(graph.domain)) {
            target.remove::<(AppliedGraph, MeshMaterial3d<GraphPbr>, Graph2d, GraphSprite)>();
            if standard.is_none()
                && desc3d.is_some()
                && let Some(base) = applied.standard
            {
                target.insert(base);
            }
            if color.is_none()
                && desc2d.is_some()
                && let Some(base) = applied.color
            {
                target.insert(base);
            }
        } else if needs_update
            || (applied.domain == MaterialDomain::Pbr && standard.is_some())
            || (applied.domain != MaterialDomain::Pbr && color.is_some())
        {
            if applied.domain == MaterialDomain::Pbr {
                if let Some(base) = standard {
                    applied.standard = Some(base.clone());
                    target.remove::<MeshMaterial3d<StandardMaterial>>();
                }
                if let Some(base) = applied.color.take()
                    && color.is_none()
                    && desc2d.is_some()
                {
                    target.insert(base);
                }
            } else {
                if let Some(base) = color {
                    applied.color = Some(base.clone());
                    target.remove::<MeshMaterial2d<ColorMaterial>>();
                }
                if let Some(base) = applied.standard.take()
                    && standard.is_none()
                    && desc3d.is_some()
                {
                    target.insert(base);
                }
            }
            target.insert(applied);
        }
    }
}
