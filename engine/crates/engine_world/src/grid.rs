use std::{
    collections::{BTreeMap, HashMap},
    io,
};

use bevy_asset::{io::Reader, Asset, AssetLoader, LoadContext};
use bevy_math::DVec3;
use bevy_reflect::TypePath;
use engine_core::{AssetUuid, WorldMode};
use serde::Deserialize;

#[derive(Deserialize)]
struct Document {
    schema_version: u32,
    cell_size: f32,
    radius: u32,
    cells: Vec<Cell>,
}

#[derive(Deserialize)]
struct Cell {
    coord: [i32; 2],
    level: AssetUuid,
    #[serde(default)]
    origin: [f64; 3],
}

#[derive(Clone, Copy)]
struct CellEntry {
    level: AssetUuid,
    origin: DVec3,
}

#[derive(Asset, TypePath)]
pub(crate) struct Partition {
    size: f32,
    radius: i32,
    cells: HashMap<[i32; 2], CellEntry>,
}

impl Partition {
    pub(crate) fn parse(bytes: &[u8]) -> io::Result<Self> {
        let doc: Document = ron::de::from_bytes(bytes).map_err(io::Error::other)?;
        if doc.schema_version != 1
            || !doc.cell_size.is_finite()
            || doc.cell_size <= 0.
            || doc.radius > 16
        {
            return Err(io::Error::other(
                "expected partition version 1, positive finite cell_size and radius 0..=16",
            ));
        }
        let mut cells = HashMap::new();
        let mut level_origins: HashMap<AssetUuid, DVec3> = HashMap::new();
        for cell in doc.cells {
            let origin = DVec3::from_array(cell.origin);
            if !origin.is_finite() {
                return Err(io::Error::other(format!(
                    "non-finite origin {:?} for partition cell {:?}",
                    cell.origin, cell.coord
                )));
            }
            if let Some(&prev_origin) = level_origins.get(&cell.level)
                && prev_origin != origin
            {
                return Err(io::Error::other(format!(
                    "conflicting origins for partition level {}",
                    cell.level
                )));
            }
            level_origins.insert(cell.level, origin);
            if cells
                .insert(
                    cell.coord,
                    CellEntry {
                        level: cell.level,
                        origin,
                    },
                )
                .is_some()
            {
                return Err(io::Error::other(format!(
                    "duplicate partition cell {:?}",
                    cell.coord
                )));
            }
        }
        Ok(Self {
            size: doc.cell_size,
            radius: doc.radius as i32,
            cells,
        })
    }

    pub(crate) fn collect(
        &self,
        pos: DVec3,
        mode: WorldMode,
        wanted: &mut BTreeMap<AssetUuid, DVec3>,
    ) {
        let center = |p: f64| {
            if !p.is_finite() {
                return None;
            }
            let cell = (p / f64::from(self.size)).floor();
            (f64::from(i32::MIN)..=f64::from(i32::MAX))
                .contains(&cell)
                .then_some(cell as i32)
        };
        let Some(x) = center(pos.x) else { return };
        let Some(y) = center(if mode == WorldMode::Mode2D {
            pos.y
        } else {
            pos.z
        }) else {
            return;
        };
        for i in x.saturating_sub(self.radius)..=x.saturating_add(self.radius) {
            for j in y.saturating_sub(self.radius)..=y.saturating_add(self.radius) {
                if let Some(&entry) = self.cells.get(&[i, j]) {
                    wanted.entry(entry.level).or_insert(entry.origin);
                }
            }
        }
    }
}

#[derive(Default, TypePath)]
pub(crate) struct PartitionLoader;

impl AssetLoader for PartitionLoader {
    type Asset = Partition;
    type Settings = ();
    type Error = io::Error;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        _: &mut LoadContext<'_>,
    ) -> io::Result<Partition> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        Partition::parse(&bytes)
    }

    fn extensions(&self) -> &[&str] {
        &["partition.ron"]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRID: &str = include_str!("../../../samples/sandbox_3d/assets/world/demo.partition.ron");

    #[test]
    fn partition_validates_bounds_and_coordinates() {
        for (old, new) in [
            ("version: 1", "version: 2"),
            ("8.0", "NaN"),
            ("8.0", "0.0"),
            ("radius: 0", "radius: 17"),
            ("(-1, 0)", "(0, 0)"),
        ] {
            assert!(Partition::parse(GRID.replace(old, new).as_bytes()).is_err());
        }
        let bad_origin = r#"(
            schema_version: 1, cell_size: 8.0, radius: 0,
            cells: [
                (coord: (0, 0), level: ("ed100000-0000-4000-8000-000000000002"), origin: (NaN, 0.0, 0.0)),
            ],
        )"#;
        assert!(Partition::parse(bad_origin.as_bytes()).is_err());

        let conflicting_origin = r#"(
            schema_version: 1, cell_size: 8.0, radius: 0,
            cells: [
                (coord: (0, 0), level: ("ed100000-0000-4000-8000-000000000002"), origin: (0.0, 0.0, 0.0)),
                (coord: (1, 0), level: ("ed100000-0000-4000-8000-000000000002"), origin: (8.0, 0.0, 0.0)),
            ],
        )"#;
        assert!(Partition::parse(conflicting_origin.as_bytes()).is_err());
    }

    #[test]
    fn partition_selects_xy_or_xz_and_unions_neighborhoods() {
        let mut grid = Partition::parse(GRID.as_bytes()).unwrap();
        let pos = DVec3::new(-0.1, 0.0, -8.0);
        let mut wanted = BTreeMap::new();
        grid.collect(pos, WorldMode::Mode3D, &mut wanted);
        assert!(wanted.is_empty());
        grid.collect(pos, WorldMode::Mode2D, &mut wanted);
        assert_eq!(
            wanted,
            BTreeMap::from([(grid.cells[&[-1, 0]].level, DVec3::ZERO)])
        );
        grid.radius = 1;
        grid.collect(pos, WorldMode::Hybrid, &mut wanted);
        assert_eq!(wanted.len(), 2);
    }

    #[test]
    fn partition_supports_f64_cell_origins_at_large_world_distances() {
        let far_ron = r#"(
            schema_version: 1, cell_size: 8.0, radius: 0,
            cells: [
                (coord: (12500000, 0), level: ("ed100000-0000-4000-8000-000000000002"), origin: (100000000.0, 0.0, 0.0)),
            ],
        )"#;
        let grid = Partition::parse(far_ron.as_bytes()).unwrap();
        let mut wanted = BTreeMap::new();
        grid.collect(DVec3::new(100_000_004.25, 0.0, 1.0), WorldMode::Mode3D, &mut wanted);
        assert_eq!(wanted.len(), 1);
        assert_eq!(
            *wanted.values().next().unwrap(),
            DVec3::new(100_000_000.0, 0.0, 0.0)
        );
    }
}
