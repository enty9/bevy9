//! Read-only indexed game packages. Keys are case-sensitive, project-relative UTF-8 paths.
//! Layout: versioned magic, contiguous payloads, JSON index, little-endian index length,
//! BLAKE3 of the index. Payload checksums cover stored bytes and are checked on demand.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use bevy_asset::io::{AssetReader, AssetReaderError, PathStream, Reader, VecReader};
use miniz_oxide::{deflate::compress_to_vec_zlib, inflate::decompress_to_vec_zlib_with_limit};
use serde::{Deserialize, Serialize};

const MAGIC: &[u8; 8] = b"B9PAK\x01\r\n";
const FOOTER: u64 = 8 + 32;
const MAX_INDEX: u64 = 16 << 20;
const MAX_ENTRY: u64 = 256 << 20;
const MAX_FILES: usize = 65_536;

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn check_key(path: &str) -> io::Result<()> {
    if path.len() > 4096
        || path.contains(['\\', ':', '\0'])
        || path.split('/').any(|s| matches!(s, "" | "." | ".."))
    {
        return Err(invalid("expected a normalized relative pak path"));
    }
    Ok(())
}

/// Converts a project-relative filesystem path to the slash-separated archive key.
/// Normalizes `.` and platform separators but never resolves `..` against the host filesystem.
pub fn package_key(path: &Path) -> io::Result<String> {
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => (),
            std::path::Component::Normal(p) => {
                parts.push(p.to_str().ok_or_else(|| invalid("non-UTF8 pak path"))?);
            }
            _ => return Err(invalid("expected a project-relative pak path")),
        }
    }
    let key = parts.join("/");
    if !key.is_empty() {
        check_key(&key)?;
    }
    Ok(key)
}

/// Per-file storage method. The writer keeps incompressible data verbatim.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Compression {
    /// Store the original bytes.
    Stored,
    /// Try zlib compression.
    Zlib,
}

#[derive(Debug, Serialize, Deserialize)]
struct Entry {
    path: String,
    offset: u64,
    stored: u64,
    size: u64,
    codec: Compression,
    checksum: String,
}

fn check_collision(entries: &BTreeMap<String, Entry>, path: &str) -> io::Result<()> {
    if entries.contains_key(path)
        || path
            .match_indices('/')
            .any(|(i, _)| entries.contains_key(&path[..i]))
    {
        return Err(invalid("duplicate pak path or file/directory collision"));
    }
    Ok(())
}

/// Streaming writer for cooking tools. Supply entries in lexicographic path order for reproducible packages.
pub struct PakWriter<W> {
    output: W,
    index: BTreeMap<String, Entry>,
    offset: u64,
}

impl<W: Write> PakWriter<W> {
    /// Starts a package on an empty output stream.
    pub fn new(mut output: W) -> io::Result<Self> {
        output.write_all(MAGIC)?;
        Ok(Self {
            output,
            index: BTreeMap::new(),
            offset: MAGIC.len() as u64,
        })
    }

    /// Appends one payload. Discard the output after a write failure.
    pub fn add(&mut self, path: &str, data: &[u8], codec: Compression) -> io::Result<()> {
        check_key(path)?;
        check_collision(&self.index, path)?;
        if self
            .index
            .last_key_value()
            .is_some_and(|(last, _)| last.as_str() >= path)
        {
            return Err(invalid("pak entries must be sorted by path"));
        }
        if data.len() as u64 > MAX_ENTRY || self.index.len() >= MAX_FILES {
            return Err(invalid("pak limit exceeded"));
        }
        let compressed = (codec == Compression::Zlib).then(|| compress_to_vec_zlib(data, 6));
        let (stored, codec) = compressed
            .as_deref()
            .filter(|c| c.len() < data.len())
            .map_or((data, Compression::Stored), |c| (c, Compression::Zlib));
        self.output.write_all(stored)?;
        self.index.insert(
            path.into(),
            Entry {
                path: path.into(),
                offset: self.offset,
                stored: stored.len() as u64,
                size: data.len() as u64,
                codec,
                checksum: blake3::hash(stored).to_hex().to_string(),
            },
        );
        self.offset += stored.len() as u64;
        Ok(())
    }

    /// Writes the index and footer and flushes the output.
    pub fn finish(mut self) -> io::Result<W> {
        let index = serde_json::to_vec(&self.index.into_values().collect::<Vec<_>>())?;
        if index.len() as u64 > MAX_INDEX {
            return Err(invalid("pak index too large"));
        }
        self.output.write_all(&index)?;
        self.output.write_all(&(index.len() as u64).to_le_bytes())?;
        self.output.write_all(blake3::hash(&index).as_bytes())?;
        self.output.flush()?;
        Ok(self.output)
    }
}

/// Validated immutable index and shared open file. Opening never scans payload data.
#[derive(Debug)]
pub struct PakArchive {
    file: Mutex<File>,
    index: BTreeMap<String, Entry>,
}

impl PakArchive {
    /// Verifies version, index checksum, names, limits and all file ranges.
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let mut file = File::open(path)?;
        let end = file.metadata()?.len();
        let mut magic = [0; 8];
        file.read_exact(&mut magic)?;
        if &magic != MAGIC || end < 8 + FOOTER {
            return Err(invalid("unsupported or truncated pak"));
        }
        file.seek(SeekFrom::End(-(FOOTER as i64)))?;
        let mut size = [0; 8];
        file.read_exact(&mut size)?;
        let size = u64::from_le_bytes(size);
        if size > MAX_INDEX || size > end - FOOTER - 8 {
            return Err(invalid("invalid pak index length"));
        }
        let mut hash = [0; 32];
        file.read_exact(&mut hash)?;
        let start = end - FOOTER - size;
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = vec![0; size as usize];
        file.read_exact(&mut bytes)?;
        if blake3::hash(&bytes).as_bytes() != &hash {
            return Err(invalid("pak index checksum mismatch"));
        }
        let entries: Vec<Entry> =
            serde_json::from_slice(&bytes).map_err(|_| invalid("invalid pak index"))?;
        if entries.len() > MAX_FILES {
            return Err(invalid("too many pak entries"));
        }
        let mut expected_offset = 8u64;
        let mut index = BTreeMap::new();
        for entry in entries {
            check_key(&entry.path)?;
            check_collision(&index, &entry.path)?;
            if index
                .last_key_value()
                .is_some_and(|(last, _)| last >= &entry.path)
                || entry.offset != expected_offset
                || entry.size > MAX_ENTRY
                || entry.stored > MAX_ENTRY
                || (entry.codec == Compression::Stored && entry.size != entry.stored)
                || blake3::Hash::from_hex(&entry.checksum).is_err()
            {
                return Err(invalid("invalid pak entry"));
            }
            expected_offset = entry
                .offset
                .checked_add(entry.stored)
                .filter(|&n| n <= start)
                .ok_or_else(|| invalid("pak range outside payload"))?;
            index.insert(entry.path.clone(), entry);
        }
        if expected_offset != start {
            return Err(invalid("invalid pak data length"));
        }
        Ok(Self {
            file: Mutex::new(file),
            index,
        })
    }

    /// Lists file keys without loading data.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.index.keys().map(String::as_str)
    }

    /// Returns the uncompressed size, or `None` if absent.
    pub fn size(&self, path: &str) -> Option<u64> {
        self.index.get(path).map(|e| e.size)
    }

    /// Seeks directly to one payload and verifies it before exposing its contents.
    pub fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        let e = self
            .index
            .get(path)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, path.to_owned()))?;
        let mut bytes = vec![0; e.stored as usize];
        {
            let mut file = self
                .file
                .lock()
                .map_err(|_| io::Error::other("pak lock poisoned"))?;
            file.seek(SeekFrom::Start(e.offset))?;
            file.read_exact(&mut bytes)?;
        }
        if blake3::hash(&bytes).to_hex().as_str() != e.checksum {
            return Err(invalid(&format!("pak checksum mismatch for {path}")));
        }
        if e.codec == Compression::Zlib {
            bytes = decompress_to_vec_zlib_with_limit(&bytes, e.size as usize)
                .map_err(|_| invalid("invalid zlib payload"))?;
            if bytes.len() as u64 != e.size {
                return Err(invalid("pak decoded length mismatch"));
            }
        }
        Ok(bytes)
    }
}

/// Bevy reader mounted at a project-relative directory inside a package.
#[derive(Clone)]
pub struct PakAssetReader {
    pak: Arc<PakArchive>,
    prefix: String,
}

impl PakAssetReader {
    /// Creates a reader rooted at `prefix`, e.g. `assets` (or empty for the package root).
    pub fn new(pak: Arc<PakArchive>, prefix: &str) -> io::Result<Self> {
        if !prefix.is_empty() {
            check_key(prefix)?;
        }
        Ok(Self {
            pak,
            prefix: if prefix.is_empty() {
                String::new()
            } else {
                format!("{prefix}/")
            },
        })
    }

    fn key(&self, path: &Path) -> Result<String, AssetReaderError> {
        Ok(format!("{}{}", self.prefix, package_key(path)?))
    }

    fn bytes(&self, key: &str, path: &Path) -> Result<VecReader, AssetReaderError> {
        self.pak.read(key).map(VecReader::new).map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                AssetReaderError::NotFound(path.into())
            } else {
                e.into()
            }
        })
    }

    fn children(&self, dir: &str) -> impl Iterator<Item = &str> {
        let prefix = if dir.is_empty() || dir.ends_with('/') {
            dir.to_owned()
        } else {
            format!("{dir}/")
        };
        self.pak
            .index
            .range(prefix.clone()..)
            .map_while(move |(s, _)| s.strip_prefix(&prefix))
    }
}

impl AssetReader for PakAssetReader {
    async fn read<'a>(&'a self, path: &'a Path) -> Result<impl Reader + 'a, AssetReaderError> {
        self.bytes(&self.key(path)?, path)
    }
    async fn read_meta<'a>(&'a self, path: &'a Path) -> Result<impl Reader + 'a, AssetReaderError> {
        self.bytes(&format!("{}.meta", self.key(path)?), path)
    }
    async fn read_directory<'a>(
        &'a self,
        path: &'a Path,
    ) -> Result<Box<PathStream>, AssetReaderError> {
        let key = self.key(path)?;
        if !self.is_directory(path).await? {
            return Err(AssetReaderError::NotFound(path.into()));
        }
        let paths: BTreeSet<PathBuf> = self
            .children(&key)
            .filter_map(|s| s.split('/').next())
            .filter(|s| !s.starts_with('.') && !s.ends_with(".meta") && !s.ends_with(".b9meta"))
            .map(|name| path.join(name))
            .collect();
        Ok(Box::new(futures_lite::stream::iter(paths)))
    }
    async fn is_directory<'a>(&'a self, path: &'a Path) -> Result<bool, AssetReaderError> {
        let key = self.key(path)?;
        if self.pak.index.contains_key(&key) {
            return Ok(false);
        }
        if path.as_os_str().is_empty() || self.children(&key).next().is_some() {
            return Ok(true);
        }
        Err(AssetReaderError::NotFound(path.into()))
    }
}
