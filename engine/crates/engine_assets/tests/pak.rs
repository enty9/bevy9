//! Package format and Bevy reader contracts.

use bevy_asset::io::{AssetReader, AssetReaderError, Reader};
use engine_assets::pak::{Compression, PakArchive, PakAssetReader, PakWriter};
use futures_lite::{future::block_on, StreamExt};
use std::{
    fs,
    io::{Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

fn fixture() -> Vec<u8> {
    let mut writer = PakWriter::new(Vec::new()).unwrap();
    for (path, data) in [
        ("assets/a", &b"abc"[..]),
        ("assets/a.meta", b"meta"),
        ("assets/sub/b", &[42; 8192][..]),
    ] {
        writer.add(path, data, Compression::Zlib).unwrap();
    }
    writer.finish().unwrap()
}

#[test]
fn mounted_reader_handles_stored_compressed_metadata_and_directories() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let data = fixture();
    assert!(data.len() < 8192);
    fs::write(file.path(), data).unwrap();
    let pak = Arc::new(PakArchive::open(file.path()).unwrap());
    let reader = PakAssetReader::new(pak, "assets").unwrap();
    block_on(async {
        for (path, expected) in [("a", &b"abc"[..]), ("sub/b", &[42; 8192][..])] {
            let mut data = Vec::new();
            reader
                .read(Path::new(path))
                .await
                .unwrap()
                .read_to_end(&mut data)
                .await
                .unwrap();
            assert_eq!(data, expected);
        }
        assert_eq!(
            reader.read_meta_bytes(Path::new("a")).await.unwrap(),
            b"meta"
        );
        let children: Vec<_> = reader
            .read_directory(Path::new(""))
            .await
            .unwrap()
            .collect()
            .await;
        assert_eq!(children, [PathBuf::from("a"), PathBuf::from("sub")]);
        assert!(matches!(
            reader.read(Path::new("missing")).await,
            Err(AssetReaderError::NotFound(_))
        ));
        assert!(reader.read(Path::new("../a")).await.is_err());
    });
}

#[test]
fn corrupt_unused_payload_is_only_checked_when_read() {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(&fixture()).unwrap();
    file.seek(SeekFrom::Start(8)).unwrap();
    file.write_all(b"!").unwrap();
    let pak = PakArchive::open(file.path()).unwrap();
    assert_eq!(pak.read("assets/a.meta").unwrap(), b"meta");
    assert!(pak.read("assets/a").is_err());
}

#[test]
fn rejects_damaged_footer_and_invalid_even_if_rehashed_index() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let mut data = fixture();
    *data.last_mut().unwrap() ^= 1;
    fs::write(file.path(), &data).unwrap();
    assert!(PakArchive::open(file.path()).is_err());
    let end = data.len() - 40;
    let size = u64::from_le_bytes(data[end..end + 8].try_into().unwrap()) as usize;
    let base = &data[..end - size];
    let index: serde_json::Value = serde_json::from_slice(&data[end - size..end]).unwrap();
    for (field, value) in [
        ("path", "../escape".into()),
        ("path", "assets/a".into()),
        ("path", "assets/a/file".into()),
        ("offset", u64::MAX.into()),
        ("size", u64::MAX.into()),
    ] {
        let mut changed = index.clone();
        changed[1][field] = value;
        let json = serde_json::to_vec(&changed).unwrap();
        let mut bytes = base.to_vec();
        bytes.extend(&json);
        bytes.extend((json.len() as u64).to_le_bytes());
        bytes.extend(blake3::hash(&json).as_bytes());
        fs::write(file.path(), bytes).unwrap();
        assert!(PakArchive::open(file.path()).is_err(), "{field}");
    }
}
