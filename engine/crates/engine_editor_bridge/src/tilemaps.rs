//! Tilemap source editing through the same registry used for scene hydration and hot reload.

use bevy_ecs::{system::In, world::World};
use bevy_remote::{builtin_methods::parse_some, BrpError, BrpResult, RemotePlugin};
use engine_assets::{AssetRegistry, TilemapAsset};
use engine_core::AssetUuid;
use serde::Deserialize;
use serde_json::{json, Value};

pub(crate) fn register(remote: RemotePlugin) -> RemotePlugin {
    remote
        .with_method_main("engine.tilemap.open", open)
        .with_method_main("engine.tilemap.save", save)
}

#[derive(Deserialize)]
struct Open {
    uuid: AssetUuid,
}

fn open(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let Open { uuid } = parse_some(params)?;
    let reg = world
        .get_resource::<AssetRegistry>()
        .ok_or_else(|| BrpError::resource_not_present("AssetRegistry"))?;
    let (map, hash) = reg
        .open_tilemap(uuid)
        .map_err(crate::brp::asset_error_to_brp)?;
    Ok(json!({ "map": map, "hash": hash }))
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Destination {
    New { relative_path: String },
    Existing { uuid: AssetUuid, hash: String },
}

#[derive(Deserialize)]
struct Save {
    destination: Destination,
    map: TilemapAsset,
}

fn save(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    crate::pie::reject_during_pie(world, "edit tilemap")?;
    let Save { destination, map } = parse_some(params)?;
    let mut reg = world
        .get_resource_mut::<AssetRegistry>()
        .ok_or_else(|| BrpError::resource_not_present("AssetRegistry"))?;
    let record = match destination {
        Destination::New { relative_path } => reg.create_tilemap(&relative_path, &map),
        Destination::Existing { uuid, hash } => reg.update_tilemap(uuid, &hash, &map),
    }
    .map_err(crate::brp::asset_error_to_brp)?;
    crate::brp::queue_missing_asset_thumbnails(world);
    Ok(json!(record))
}
