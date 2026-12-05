use bevy_asset::{io::Reader, AssetLoader, LoadContext};
use bevy_math::{Vec2, Vec3};
use bevy_reflect::TypePath;
use engine_assets::TilemapAsset;
use engine_core::AssetUuid;
use serde::Deserialize;

use crate::{BakeError, NavMesh};

#[derive(Deserialize)]
struct Document {
    schema_version: u32,
    source: Source,
}

#[derive(Deserialize)]
enum Source {
    TileLayer {
        asset: AssetUuid,
        layer: usize,
        scale: f32,
    },
    Polygons {
        vertices: Vec<Vec2>,
        triangles: Vec<[u32; 3]>,
    },
    Geometry {
        vertices: Vec<Vec3>,
        triangles: Vec<[u32; 3]>,
        max_slope_degrees: f32,
    },
}

#[derive(Default, TypePath)]
pub(crate) struct NavLoader;

impl AssetLoader for NavLoader {
    type Asset = NavMesh;
    type Settings = ();
    type Error = bevy_asset::io::AssetReaderError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        ctx: &mut LoadContext<'_>,
    ) -> Result<NavMesh, Self::Error> {
        use std::io::Error;
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        let doc: Document = ron::de::from_bytes(&bytes).map_err(Error::other)?;
        if doc.schema_version != 1 {
            return Err(Error::other("unsupported .nav.ron version").into());
        }
        let baked: Result<NavMesh, BakeError> = match doc.source {
            Source::Polygons {
                vertices,
                triangles,
            } => NavMesh::from_polygons(&vertices, &triangles),
            Source::Geometry {
                vertices,
                triangles,
                max_slope_degrees,
            } => NavMesh::from_geometry(vertices, &triangles, max_slope_degrees),
            Source::TileLayer {
                asset,
                layer,
                scale,
            } => {
                let map = ctx
                    .load_builder()
                    .load_value::<TilemapAsset>(format!("uuid://{asset}.tilemap.ron"))
                    .await
                    .map_err(Error::other)?;
                NavMesh::from_tilemap(map.get(), layer, scale)
            }
        };
        Ok(baked.map_err(Error::other)?)
    }

    fn extensions(&self) -> &[&str] {
        &["nav.ron"]
    }
}
