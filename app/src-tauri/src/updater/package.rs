// SPDX-License-Identifier: AGPL-3.0-or-later
//! Format wspólny dla programu i narzędzia wydawniczego.
use config::{bundles, signing};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Cursor, Read};

pub const KEYS: &str = include_str!("../../update-keys.pub");
pub const MAX_PACKAGE: u64 = 128 << 20;
pub const MAX_MANIFEST: u64 = 64 << 10;
pub type Files = BTreeMap<String, Vec<u8>>;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Package {
    pub revision: u32,
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub backend: String,
    #[serde(default)]
    pub notes: String,
    pub frontend: Option<Package>,
    pub languages: Option<Package>,
    pub windows_x64: Option<Package>,
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Frontend,
    Languages,
    WindowsX64,
}

impl Kind {
    pub fn file(self) -> &'static str {
        match self {
            Self::Frontend => "frontend.zip",
            Self::Languages => "languages.zip",
            Self::WindowsX64 => "backend-windows-x64.zip",
        }
    }
}

impl Manifest {
    pub fn package(&self, kind: Kind) -> Option<&Package> {
        match kind {
            Kind::Frontend => self.frontend.as_ref(),
            Kind::Languages => self.languages.as_ref(),
            Kind::WindowsX64 => self.windows_x64.as_ref(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Signed {
    pub json: String,
    pub signature: String,
}

impl Signed {
    pub fn verify(&self, keys: &str) -> Result<Manifest, String> {
        signing::verify(&signing::parse_public_keys(keys)?, self.json.as_bytes(), &self.signature)
            .map_err(|_| i18n::tr!("Invalid application update signature."))?;
        let m: Manifest = serde_json::from_str(&self.json).map_err(|e| e.to_string())?;
        if m.backend.split('.').count() != 3
            || !m.backend.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            || bundles::parse_version(&m.backend).is_none()
        {
            return Err(invalid());
        }
        for p in [&m.frontend, &m.languages, &m.windows_x64].into_iter().flatten() {
            if p.size == 0
                || p.size > MAX_PACKAGE
                || p.revision == 0
                || p.sha256.len() != 64
                || !p.sha256.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err(invalid());
            }
        }
        Ok(m)
    }
}

pub fn invalid() -> String {
    i18n::tr!("Invalid or incompatible application update.")
}

// Archiwum pozostaje w pamięci. Żadna nazwa z ZIP nie trafia do systemu plików.
pub fn unpack(kind: Kind, package: &Package, bytes: &[u8]) -> Result<Files, String> {
    if bytes.len() as u64 != package.size || bundles::sha256_hex(bytes) != package.sha256 {
        return Err(invalid());
    }
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    if zip.is_empty() || zip.len() > 2048 {
        return Err(invalid());
    }
    let mut left = match kind {
        Kind::Frontend => 32 << 20,
        Kind::Languages => 8 << 20,
        Kind::WindowsX64 => 256 << 20,
    };
    let mut files = Files::new();
    for i in 0..zip.len() {
        let f = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = f.name().map_err(|_| invalid())?.into_owned();
        if !f.is_file()
            || f.is_symlink()
            || f.size() > left
            || name.contains(['\\', ':'])
            || name.split('/').any(|p| matches!(p, "" | "." | ".."))
        {
            return Err(invalid());
        }
        let mut data = Vec::new();
        f.take(left + 1).read_to_end(&mut data).map_err(|e| e.to_string())?;
        left = left.checked_sub(data.len() as u64).ok_or_else(invalid)?;
        match kind {
            Kind::Languages => {
                let dict: BTreeMap<String, String> = serde_json::from_slice(&data).map_err(|_| invalid())?;
                if name.contains('/')
                    || !name.ends_with(".json")
                    || dict.get("en").is_none_or(|s| s.trim().is_empty())
                    || dict.get("name").is_none_or(|s| s.trim().is_empty())
                {
                    return Err(invalid());
                }
            }
            Kind::WindowsX64 if name != "plyline.exe" || !data.starts_with(b"MZ") => return Err(invalid()),
            Kind::Frontend if name == "index.html" => {
                use tauri::utils::assets::{SCRIPT_NONCE_TOKEN, STYLE_NONCE_TOKEN};
                let html = String::from_utf8(data).map_err(|_| invalid())?;
                if !html.contains("<script>") {
                    return Err(invalid());
                }
                data = html
                    .replace("<script>", &format!(r#"<script nonce="{SCRIPT_NONCE_TOKEN}">"#))
                    .replace("<style>", &format!(r#"<style nonce="{STYLE_NONCE_TOKEN}">"#))
                    .into_bytes();
            }
            _ => {}
        }
        if files.insert(format!("/{name}"), data).is_some() {
            return Err(invalid());
        }
    }
    if kind == Kind::Frontend && !files.contains_key("/index.html") {
        return Err(invalid());
    }
    Ok(files)
}
