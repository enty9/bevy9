//! A project-owned plugin shared by `plugin_host` and `game_player`.

use bevy_app::{App, PostUpdate, Update};
use bevy_asset::{
    io::Reader, Asset, AssetApp, AssetLoader, AssetServer, Assets, Handle, LoadContext,
};
use bevy_ecs::prelude::*;
use bevy_reflect::{Reflect, TypePath};
use engine_sdk::{register_scene_component, rhai, EditorExtensions, EnginePlugin, RangeSchema};
use serde_json::json;

#[derive(Component, Reflect, Default)]
#[reflect(Component)]
pub struct Gauge {
    pub percent: f32,
    pub dial: String,
}

#[derive(Asset, TypePath)]
struct Dial(String);

#[derive(TypePath)]
struct DialLoader;

impl AssetLoader for DialLoader {
    type Asset = Dial;
    type Settings = ();
    type Error = anyhow::Error;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        (): &(),
        _: &mut LoadContext<'_>,
    ) -> anyhow::Result<Dial> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        Ok(Dial(std::str::from_utf8(&bytes)?.trim().to_owned()))
    }

    fn extensions(&self) -> &[&str] {
        &["dial"]
    }
}

#[derive(Component)]
struct GaugeDial(Handle<Dial>);

fn load_dials(
    mut commands: Commands,
    gauges: Query<(Entity, &Gauge), Changed<Gauge>>,
    server: Res<AssetServer>,
) {
    for (entity, gauge) in &gauges {
        if gauge.dial.is_empty() {
            commands.entity(entity).remove::<GaugeDial>();
        } else {
            commands
                .entity(entity)
                .insert(GaugeDial(server.load(gauge.dial.clone())));
        }
    }
}

#[derive(Resource, Default)]
pub struct GaugeReport(pub Vec<(String, f32)>);

fn draw_gauges(mut gauges: Query<(&Gauge, &mut bevy_sprite::Sprite)>) {
    for (gauge, mut sprite) in &mut gauges {
        let size = Some(bevy_math::Vec2::new(
            3. * gauge.percent.clamp(0., 100.),
            36.,
        ));
        if sprite.custom_size != size {
            sprite.custom_size = size;
        }
    }
}

fn measure(
    gauges: Query<(&Gauge, &GaugeDial)>,
    dials: Res<Assets<Dial>>,
    mut report: ResMut<GaugeReport>,
) {
    report.0.clear();
    for (gauge, handle) in &gauges {
        if let Some(dial) = dials.get(&handle.0) {
            report.0.push((dial.0.clone(), gauge.percent));
        }
    }
}

pub struct Demo;

impl EnginePlugin for Demo {
    fn build(&self, app: &mut App) {
        register_scene_component::<Gauge>(app);
        app.init_asset::<Dial>()
            .register_asset_loader(DialLoader)
            .init_resource::<GaugeReport>()
            .add_systems(Update, (load_dials, measure).chain())
            .add_systems(PostUpdate, draw_gauges);
    }

    fn register_rhai(&self, engine: &mut rhai::Engine) {
        engine.register_fn("gauge_fraction", |percent: f64| percent / 100.0);
    }

    fn register_editor(&self, editor: &mut EditorExtensions) -> anyhow::Result<()> {
        editor.query("game.gauges", |world, _| {
            Ok(world
                .resource::<GaugeReport>()
                .0
                .iter()
                .map(|(dial, percent)| json!({"dial":dial, "percent":percent}))
                .collect())
        })?;
        editor.tab("game.gauges", "Gauges", json!({"type":"array", "items": {"type":"object", "properties": {
            "dial": {"type":"string", "title":"Dial"}, "percent": {"type":"number", "title":"Charge (%)"}
        }}}))?;
        editor.range(
            Gauge::type_path(),
            "percent",
            RangeSchema {
                title: "Charge (%)".into(),
                minimum: 0.,
                maximum: 100.,
                multiple_of: 1.,
            },
        )
    }
}
