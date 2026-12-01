//! Read-only inspection of a registered model, including nodes without an ECS GUID.

use std::{
    fs::File,
    io::{BufRead, BufReader, Read},
    path::Path,
};

use bevy_ecs::system::{In, Res};
use bevy_remote::{builtin_methods::parse_some, BrpError, BrpResult};
use engine_assets::{AssetError, AssetRegistry};
use engine_core::AssetUuid;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
struct Request {
    uuid: AssetUuid,
}

// GLBs can contain gigabytes of meshes/textures; the first (JSON) chunk is all the
// inspector needs. Never open external buffer URIs or decode animation samples here.
fn document(path: &Path) -> Result<gltf::Document, BrpError> {
    let mut file = BufReader::new(File::open(path).map_err(BrpError::internal)?);
    let root = if file
        .fill_buf()
        .map_err(BrpError::internal)?
        .starts_with(b"glTF")
    {
        let mut header = [0; 20];
        file.read_exact(&mut header).map_err(BrpError::internal)?;
        if header[4..8] != 2u32.to_le_bytes() || &header[16..20] != b"JSON" {
            return Err(BrpError::internal("expected a GLB v2 JSON chunk"));
        }
        let length = u32::from_le_bytes(header[12..16].try_into().unwrap());
        serde_json::from_reader(file.take(length.into()))
    } else {
        serde_json::from_reader(file)
    }
    .map_err(BrpError::internal)?;
    gltf::Document::from_json(root).map_err(BrpError::internal)
}

pub(crate) fn inspect(
    In(params): In<Option<Value>>,
    registry: Option<Res<AssetRegistry>>,
) -> BrpResult {
    let Request { uuid } = parse_some(params)?;
    let reg = registry.ok_or_else(|| BrpError::resource_not_present("AssetRegistry"))?;
    let path = reg
        .resolve_abs_path(uuid)
        .ok_or_else(|| crate::brp::asset_error_to_brp(AssetError::NotFound(uuid)))?;
    if reg.gltf_settings(uuid).is_none() {
        return Err(crate::brp::asset_error_to_brp(AssetError::InvalidData(
            "expected a glTF model".into(),
        )));
    }
    let gltf = document(&path)?;
    let nodes: Vec<_> = gltf.nodes().map(|n| json!({
        "name": n.name().map(str::to_owned).unwrap_or_else(|| format!("Node {}", n.index())),
        "children": n.children().map(|c| c.index()).collect::<Vec<_>>(),
    })).collect();
    let skins: Vec<_> = gltf.skins().map(|s| json!({
        "name": s.name().map(str::to_owned).unwrap_or_else(|| format!("Skin {}", s.index())),
        "joints": s.joints().map(|n| n.index()).collect::<Vec<_>>(),
    })).collect();
    let clips: Vec<_> = gltf.animations().map(|animation| {
        let mut duration = Some(0f64);
        let channels: Vec<_> = animation.channels().map(|ch| {
            let sampler = ch.sampler();
            let input = sampler.input();
            // glTF animation input accessors carry time bounds, including for external buffers.
            let end = input.max().and_then(|v| v.get(0)?.as_f64());
            duration = duration.zip(end).map(|(a, b)| a.max(b));
            json!({ "node": ch.target().node().index(), "property": format!("{:?}", ch.target().property()),
                "interpolation": format!("{:?}", sampler.interpolation()), "keys": input.count() })
        }).collect();
        json!({"name": animation.name().map(str::to_owned).unwrap_or_else(|| format!("Animation{}", animation.index())), "duration": duration, "channels": channels})
    }).collect();
    Ok(json!({ "nodes": nodes, "skins": skins, "clips": clips }))
}
