//! Write a v1 archive from an explicit file list (no cooking or dependency discovery).
//! Usage: `pack_files PROJECT_DIR OUTPUT.pak RELATIVE_FILE...`.

use std::{
    collections::BTreeSet,
    env, fs, io,
    path::{Path, PathBuf},
};

use engine_assets::pak::{package_key, Compression, PakWriter};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let usage = "usage: pack_files PROJECT_DIR OUTPUT.pak RELATIVE_FILE...";
    let project = PathBuf::from(args.next().ok_or(usage)?).canonicalize()?;
    let output = PathBuf::from(args.next().ok_or(usage)?);
    let keys: BTreeSet<_> = args
        .map(|arg| package_key(Path::new(&arg)))
        .collect::<io::Result<_>>()?;
    if keys.is_empty() {
        return Err(usage.into());
    }

    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    let mut writer = PakWriter::new(temp.as_file_mut())?;
    for key in keys {
        let path = project.join(&key).canonicalize()?;
        if !path.starts_with(&project) || !path.is_file() {
            return Err(format!("not a file in the project: {key}").into());
        }
        writer.add(&key, &fs::read(path)?, Compression::Zlib)?;
    }
    writer.finish()?;
    temp.persist_noclobber(&output)?;
    Ok(())
}
