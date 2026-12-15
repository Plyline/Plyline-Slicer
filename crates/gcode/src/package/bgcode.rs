// SPDX-License-Identifier: AGPL-3.0-or-later
//! Binarny G-code Prusy (`.bgcode`) według specyfikacji libbgcode
//! (<https://github.com/prusa3d/libbgcode>, `doc/specifications.md`).
//!
//! Konwersja z tekstu jak `from_ascii_to_binary` w libbgcode (`convert/convert.cpp`):
//! - nagłówek pliku `GCDE`, wersja 1, sumy kontrolne CRC32,
//! - blok metadanych pliku (`Producer`, `Produced on`),
//! - blok metadanych drukarki (model, filament, dysza, temperatury, czas, zużycie…),
//! - bloki miniatur z komentarzy `; thumbnail begin` / `; thumbnail_QOI begin`,
//! - blok metadanych wydruku i blok metadanych slicera (`; prusaslicer_config = begin…end`),
//! - G-code w blokach do 64 KiB, na granicach linii.
//!
//! Wszystkie bloki bez kompresji i bez kodowania MeatPack (dozwolone przez specyfikację),
//! metadane w kodowaniu INI (`klucz=wartość\n`).

use base64::Engine as _;

const MAGIC: &[u8; 4] = b"GCDE";
const VERSION: u32 = 1;
const CHECKSUM_CRC32: u16 = 1;
const GCODE_BLOCK: usize = 65536;

/// Rodzaje bloków.
pub mod block {
    pub const FILE_METADATA: u16 = 0;
    pub const GCODE: u16 = 1;
    pub const SLICER_METADATA: u16 = 2;
    pub const PRINTER_METADATA: u16 = 3;
    pub const PRINT_METADATA: u16 = 4;
    pub const THUMBNAIL: u16 = 5;
}

/// Formaty miniatur w bloku.
pub mod image {
    pub const PNG: u16 = 0;
    pub const JPG: u16 = 1;
    pub const QOI: u16 = 2;
}

/// CRC-32 (IEEE, wielomian 0xEDB88320) – jak `crc32_sw` w libbgcode.
pub fn crc32(mut crc: u32, data: &[u8]) -> u32 {
    crc ^= 0xFFFF_FFFF;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    crc ^ 0xFFFF_FFFF
}

/// Blok bez kompresji: nagłówek (typ, kompresja 0, rozmiar), parametry, dane, CRC32.
fn push_block(out: &mut Vec<u8>, kind: u16, params: &[u8], data: &[u8]) {
    let start = out.len();
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(params);
    out.extend_from_slice(data);
    let crc = crc32(0, &out[start..]);
    out.extend_from_slice(&crc.to_le_bytes());
}

fn ini(pairs: &[(String, String)]) -> Vec<u8> {
    let mut v = Vec::new();
    for (k, val) in pairs {
        v.extend_from_slice(k.as_bytes());
        v.push(b'=');
        v.extend_from_slice(val.as_bytes());
        v.push(b'\n');
    }
    v
}

/// Klucze metadanych drukarki i wydruku (kolejność jak w libbgcode).
const PRINTER_KEYS: &[&str] = &[
    "printer_model",
    "filament_type",
    "filament_abrasive",
    "nozzle_diameter",
    "nozzle_high_flow",
    "bed_temperature",
    "brim_width",
    "fill_density",
    "layer_height",
    "temperature",
    "ironing",
    "support_material",
    "max_layer_z",
    "extruder_colour",
    "filament used [mm]",
    "filament used [cm3]",
    "filament used [g]",
    "filament cost",
    "estimated printing time (normal mode)",
    "estimated printing time (silent mode)",
    "total filament used for wipe tower [g]",
    "total toolchanges",
    "objects_info",
];
/// Klucze, które w tekście są też w bloku konfiguracji (czytane tylko poza nim).
const SHARED_IN_CONFIG: &[&str] = &[
    "printer_model",
    "filament_type",
    "filament_abrasive",
    "nozzle_diameter",
    "nozzle_high_flow",
    "bed_temperature",
    "brim_width",
    "fill_density",
    "layer_height",
    "temperature",
    "ironing",
    "support_material",
    "extruder_colour",
];
const PRINT_KEYS: &[&str] = &[
    "total toolchanges",
    "filament used [mm]",
    "filament used [cm3]",
    "filament used [g]",
    "filament cost",
    "total filament used [g]",
    "total filament cost",
    "total filament used for wipe tower [g]",
    "estimated printing time (normal mode)",
    "estimated printing time (silent mode)",
    "estimated first layer printing time (normal mode)",
    "estimated first layer printing time (silent mode)",
];

/// Tekst G-code → `.bgcode`. Komentarze z metadanymi, miniaturami i konfiguracją trafiają
/// do bloków metadanych; reszta (z pozostałymi komentarzami) do bloków G-code.
pub fn from_ascii(text: &str) -> Vec<u8> {
    let mut meta: std::collections::HashMap<&str, String> = std::collections::HashMap::new();
    let mut config: Vec<(String, String)> = Vec::new();
    let mut thumbs: Vec<(u16, u16, u16, Vec<u8>)> = Vec::new();
    let mut producer = (format!("Plyline Slicer {}", env!("CARGO_PKG_VERSION")), String::new());
    let mut gcode = String::with_capacity(text.len());
    let mut in_config = false;
    let mut thumb: Option<(u16, u16, u16, String)> = None;
    for line in text.lines() {
        let body = line.trim().strip_prefix(';').map(str::trim);
        if let Some(c) = body {
            // Miniatury.
            if let Some((fmt, w, h, b64)) = thumb.as_mut() {
                if c.starts_with("thumbnail") && c.ends_with(" end") {
                    if let Ok(data) = base64::engine::general_purpose::STANDARD.decode(b64.as_bytes()) {
                        thumbs.push((*fmt, *w, *h, data));
                    }
                    thumb = None;
                } else {
                    b64.push_str(c);
                }
                continue;
            }
            let begin = [
                ("thumbnail begin", image::PNG),
                ("thumbnail_JPG begin", image::JPG),
                ("thumbnail_QOI begin", image::QOI),
            ]
            .into_iter()
            .find_map(|(tag, f)| c.strip_prefix(tag).map(|r| (f, r.trim())));
            if let Some((fmt, rest)) = begin {
                let dims = rest.split_whitespace().next().unwrap_or("");
                if let Some((w, h)) = dims.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))) {
                    thumb = Some((fmt, w, h, String::new()));
                    continue;
                }
            }
            if let Some(rest) = c.strip_prefix("generated by ") {
                // „generated by Plyline Slicer 0.1.0 on 2026-12-14 at 19:03:39 UTC”.
                let (who, when) = rest.split_once(" on ").unwrap_or((rest, ""));
                producer = (who.trim().to_string(), when.trim().to_string());
                continue;
            }
            if let Some((k, v)) = c.split_once('=') {
                let (k, v) = (k.trim(), v.trim());
                if k == "prusaslicer_config" {
                    in_config = v == "begin";
                    continue;
                }
                if in_config {
                    config.push((k.to_string(), v.to_string()));
                    // Klucze współdzielone z konfiguracją: wartość z konfiguracji, gdy nie było innej.
                    if let Some(key) = PRINTER_KEYS.iter().find(|p| **p == k) {
                        meta.entry(key).or_insert_with(|| v.to_string());
                    }
                    continue;
                }
                if let Some(key) =
                    PRINTER_KEYS.iter().chain(PRINT_KEYS).find(|p| **p == k && !SHARED_IN_CONFIG.contains(p))
                {
                    meta.entry(key).or_insert_with(|| v.to_string());
                    continue;
                }
            }
            if let Some(z) = c.strip_prefix("max_z_height:") {
                meta.entry("max_layer_z").or_insert_with(|| z.trim().to_string());
                continue;
            }
        }
        gcode.push_str(line);
        gcode.push('\n');
    }

    let mut out = Vec::with_capacity(text.len() + 4096);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&CHECKSUM_CRC32.to_le_bytes());
    let enc_ini = 0u16.to_le_bytes();

    let mut file_meta = vec![("Producer".to_string(), producer.0)];
    if !producer.1.is_empty() {
        file_meta.push(("Produced on".to_string(), producer.1));
    }
    push_block(&mut out, block::FILE_METADATA, &enc_ini, &ini(&file_meta));
    let pick = |keys: &[&str]| -> Vec<(String, String)> {
        keys.iter().filter_map(|k| meta.get(k).map(|v| (k.to_string(), v.clone()))).collect()
    };
    push_block(&mut out, block::PRINTER_METADATA, &enc_ini, &ini(&pick(PRINTER_KEYS)));
    for (fmt, w, h, data) in &thumbs {
        let mut params = Vec::with_capacity(6);
        params.extend_from_slice(&fmt.to_le_bytes());
        params.extend_from_slice(&w.to_le_bytes());
        params.extend_from_slice(&h.to_le_bytes());
        push_block(&mut out, block::THUMBNAIL, &params, data);
    }
    push_block(&mut out, block::PRINT_METADATA, &enc_ini, &ini(&pick(PRINT_KEYS)));
    push_block(&mut out, block::SLICER_METADATA, &enc_ini, &ini(&config));
    // G-code: bloki do 64 KiB podzielone na końcach linii (dłuższa linia – osobny blok).
    let bytes = gcode.as_bytes();
    let mut start = 0;
    while start < bytes.len() {
        let mut end = (start + GCODE_BLOCK).min(bytes.len());
        if end < bytes.len()
            && let Some(nl) = bytes[start..end].iter().rposition(|&b| b == b'\n')
        {
            end = start + nl + 1;
        }
        push_block(&mut out, block::GCODE, &0u16.to_le_bytes(), &bytes[start..end]);
        start = end;
    }
    out
}

/// Blok odczytany z `.bgcode`.
#[derive(Debug, Clone)]
pub struct Block {
    pub kind: u16,
    pub params: Vec<u8>,
    pub data: Vec<u8>,
}

/// Odczyt `.bgcode` bez kompresji ze sprawdzeniem sum CRC32 (do testów i kontroli).
pub fn read(data: &[u8]) -> Result<Vec<Block>, String> {
    if data.len() < 10 || &data[..4] != MAGIC {
        return Err("not a binary G-code file".into());
    }
    let u16_at = |p: usize| -> Result<u16, String> {
        data.get(p..p + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or_else(|| "truncated".to_string())
    };
    let u32_at = |p: usize| -> Result<u32, String> {
        data.get(p..p + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| "truncated".to_string())
    };
    if u32_at(4)? != VERSION {
        return Err("unsupported version".into());
    }
    let crc = u16_at(8)? == CHECKSUM_CRC32;
    let mut pos = 10;
    let mut blocks = Vec::new();
    while pos < data.len() {
        let kind = u16_at(pos)?;
        if u16_at(pos + 2)? != 0 {
            return Err("compressed blocks are not supported".into());
        }
        let size = u32_at(pos + 4)? as usize;
        let params_len = if kind == block::THUMBNAIL { 6 } else { 2 };
        let end = pos + 8 + params_len + size;
        let params = data.get(pos + 8..pos + 8 + params_len).ok_or("truncated")?.to_vec();
        let payload = data.get(pos + 8 + params_len..end).ok_or("truncated")?.to_vec();
        if crc {
            let stored = u32_at(end)?;
            if crc32(0, &data[pos..end]) != stored {
                return Err(format!("CRC mismatch in block at {pos}"));
            }
        }
        pos = end + if crc { 4 } else { 0 };
        blocks.push(Block { kind, params, data: payload });
    }
    Ok(blocks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_matches_reference() {
        // Wartość wzorcowa CRC-32/ISO-HDLC dla „123456789”.
        assert_eq!(crc32(0, b"123456789"), 0xCBF4_3926);
        // Liczenie w częściach daje to samo (jak Checksum::append w libbgcode).
        assert_eq!(crc32(crc32(0, b"1234"), b"56789"), 0xCBF4_3926);
    }

    #[test]
    fn converts_and_reads_back() {
        let png = base64::engine::general_purpose::STANDARD.encode(b"\x89PNGdata");
        let text = format!(
            "; generated by Plyline Slicer 0.1.0 on 2026-12-14 at 19:03:39 UTC\n;\n; thumbnail begin 16x16 {}\n; {png}\n; thumbnail end\n;\n\
             ; estimated printing time (normal mode) = 1m 2s\n; filament used [mm] = 12.5\n; max_z_height: 0.4\n\
             M862.3 P \"MK4S\" ; printer model check\nG28\nG1 X1 Y1 E0.5\n\
             ; prusaslicer_config = begin\n; printer_model = MK4S\n; nozzle_diameter = 0.4\n; prusaslicer_config = end\n",
            png.len()
        );
        let bin = from_ascii(&text);
        assert_eq!(&bin[..4], b"GCDE");
        let blocks = read(&bin).unwrap();
        let kinds: Vec<u16> = blocks.iter().map(|b| b.kind).collect();
        assert_eq!(
            kinds,
            [
                block::FILE_METADATA,
                block::PRINTER_METADATA,
                block::THUMBNAIL,
                block::PRINT_METADATA,
                block::SLICER_METADATA,
                block::GCODE
            ]
        );
        let s = |b: &Block| String::from_utf8_lossy(&b.data).into_owned();
        assert!(s(&blocks[0]).contains("Producer=Plyline Slicer 0.1.0\n"));
        let printer = s(&blocks[1]);
        assert!(printer.starts_with("printer_model=MK4S\n"), "{printer}");
        assert!(printer.contains("nozzle_diameter=0.4\n") && printer.contains("max_layer_z=0.4\n"));
        assert!(printer.contains("estimated printing time (normal mode)=1m 2s\n"));
        assert_eq!(blocks[2].params, [0, 0, 16, 0, 16, 0]);
        assert_eq!(blocks[2].data, b"\x89PNGdata");
        assert!(s(&blocks[3]).contains("filament used [mm]=12.5\n"));
        assert_eq!(s(&blocks[4]), "printer_model=MK4S\nnozzle_diameter=0.4\n");
        let g = s(&blocks[5]);
        assert!(g.starts_with(";\n;\nM862.3 P \"MK4S\"") && g.ends_with("G1 X1 Y1 E0.5\n"), "{g}");
        assert!(!g.contains("thumbnail") && !g.contains("prusaslicer_config"));
        // Uszkodzony bajt → błąd sumy kontrolnej.
        let mut bad = bin.clone();
        let last = bad.len() - 6;
        bad[last] ^= 1;
        assert!(read(&bad).unwrap_err().contains("CRC"));
    }

    #[test]
    fn long_gcode_is_split_on_lines() {
        let text: String = (0..20000).map(|i| format!("G1 X{i} Y{i}\n")).collect();
        let blocks = read(&from_ascii(&text)).unwrap();
        let g: Vec<&Block> = blocks.iter().filter(|b| b.kind == block::GCODE).collect();
        assert!(g.len() > 1);
        assert!(g.iter().all(|b| b.data.len() <= GCODE_BLOCK && b.data.ends_with(b"\n")));
        let joined: Vec<u8> = g.iter().flat_map(|b| b.data.clone()).collect();
        assert_eq!(joined, text.as_bytes());
    }
}
