// SPDX-License-Identifier: AGPL-3.0-or-later
//! cargo run -p plyline --example package_update -- <key> <ui-rev> <lang-rev> [plyline.exe]
#[path = "../src/updater/package.rs"]
mod package;

use config::{bundles, signing::SecretKey};
use package::*;
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn collect(dir: &Path, paths: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        if ty.is_dir() {
            collect(&entry.path(), paths)?;
        } else if ty.is_file() {
            paths.push(entry.path());
        } else {
            return Err(format!("Unexpected link: {}", entry.path().display()).into());
        }
    }
    Ok(())
}

fn archive(out: &Path, kind: Kind, revision: u32, dir: &Path) -> Result<Option<Package>> {
    if revision == 0 {
        return Ok(None);
    }
    let mut paths = Vec::new();
    if kind == Kind::WindowsX64 {
        paths.push(dir.to_owned());
    } else {
        collect(dir, &mut paths)?;
        paths.sort();
    }
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default().last_modified_time(zip::DateTime::default());
    for path in paths {
        let name = if kind == Kind::WindowsX64 {
            "plyline.exe".to_owned()
        } else {
            path.strip_prefix(dir)?.to_string_lossy().replace('\\', "/")
        };
        if kind == Kind::Languages && (name == "example.json" || !name.ends_with(".json")) {
            continue;
        }
        zip.start_file(name, options)?;
        zip.write_all(&fs::read(path)?)?;
    }
    let data = zip.finish()?.into_inner();
    let p = Package { revision, size: data.len() as u64, sha256: bundles::sha256_hex(&data) };
    unpack(kind, &p, &data)?;
    fs::write(out.join(kind.file()), data)?;
    Ok(Some(p))
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if !(3..=4).contains(&args.len()) {
        return Err("Usage: package_update <key> <ui-rev or 0> <lang-rev or 0> [Windows x64 EXE]".into());
    }
    let key = SecretKey::parse(&fs::read_to_string(&args[0])?)?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = root.join("target/update");
    fs::create_dir_all(&out)?;
    let manifest = Manifest {
        backend: env!("CARGO_PKG_VERSION").into(),
        notes: std::env::var("PLYLINE_NOTES").unwrap_or_default(),
        frontend: archive(&out, Kind::Frontend, args[1].to_string_lossy().parse()?, &root.join("app/build"))?,
        languages: archive(&out, Kind::Languages, args[2].to_string_lossy().parse()?, &root.join("lang"))?,
        windows_x64: args.get(3).map(|p| archive(&out, Kind::WindowsX64, 1, Path::new(p))).transpose()?.flatten(),
    };
    let json = serde_json::to_string_pretty(&manifest)?;
    if json.len() as u64 > MAX_MANIFEST {
        return Err(invalid().into());
    }
    let signed = Signed { signature: key.sign(json.as_bytes()), json };
    let verified = signed.verify(KEYS)?;
    for kind in [Kind::Frontend, Kind::Languages, Kind::WindowsX64] {
        if let Some(p) = verified.package(kind) {
            println!("{}: {} bytes", kind.file(), p.size);
        } else if out.join(kind.file()).exists() {
            fs::remove_file(out.join(kind.file()))?;
        }
    }
    fs::write(out.join("manifest.json"), signed.json)?;
    fs::write(out.join("manifest.json.sig"), signed.signature)?;
    println!("Signed manifest and packages: {}", out.canonicalize()?.display());
    Ok(())
}
