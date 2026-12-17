// SPDX-License-Identifier: AGPL-3.0-or-later
//! Odczyt plików `<producent>.opc` – pamięci podręcznej profili systemowych OrcaSlicera
//! (od wersji 2.3). Format według `src/libslic3r/PresetCacheFormat.cpp` w źródłach Orca
//! (AGPL-3.0): 20-bajtowy nagłówek (magia `ZCRO`, wersja 2, długość, CRC32), potem
//! archiwum binarne cereal (little-endian, długości jako u64):
//! wersja, nazwa i wersja producenta, słownik kluczy (nazwa, typ, nazwy wartości wyliczeń),
//! mapa producentów, listy presetów procesu, filamentu i drukarki, licznik błędów.
//! Wartości zamieniamy na tekst w postaci, w jakiej Orca zapisuje je w plikach JSON
//! (`"0.2"`, `"15%"`, `"1"`, `["0.4"]`), żeby dalej obsługiwać oba źródła jednakowo.

use super::{Kind, OrcaPreset};
use indexmap::IndexMap;
use serde_json::Value;

const MAGIC: &[u8; 4] = b"ZCRO";
const VERSION: u32 = 2;

/// Producent z pliku `.opc`: nazwa, wersja profili i modele drukarek.
#[derive(Debug, Clone, Default)]
pub struct OpcVendor {
    pub name: String,
    /// Nazwa wyświetlana producenta (np. „Bambu Lab” dla `BBL`).
    pub full_name: String,
    pub version: String,
    pub models: Vec<OpcModel>,
}

#[derive(Debug, Clone, Default)]
pub struct OpcModel {
    pub id: String,
    pub name: String,
    pub family: String,
    /// Średnice dysz (warianty).
    pub variants: Vec<String>,
}

struct Reader<'a> {
    d: &'a [u8],
    p: usize,
}

type R<T> = Result<T, String>;

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> R<&'a [u8]> {
        let end =
            self.p.checked_add(n).filter(|&e| e <= self.d.len()).ok_or_else(|| i18n::tr!(".opc file is truncated"))?;
        let s = &self.d[self.p..end];
        self.p = end;
        Ok(s)
    }
    fn u8(&mut self) -> R<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> R<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> R<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn i32(&mut self) -> R<i32> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> R<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn f64(&mut self) -> R<f64> {
        Ok(f64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    /// Długość kolekcji – ograniczona do tego, co może się zmieścić w pozostałych bajtach.
    fn len(&mut self) -> R<usize> {
        let n = self.u64()?;
        if n > (self.d.len() - self.p) as u64 {
            return Err(i18n::tr!(".opc file: invalid length"));
        }
        Ok(n as usize)
    }
    fn str(&mut self) -> R<String> {
        let n = self.len()?;
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
    fn strings(&mut self) -> R<Vec<String>> {
        let n = self.len()?;
        (0..n).map(|_| self.str()).collect()
    }
}

/// Liczba tak, jak zapisuje ją Orca (bez zbędnego `.0`).
fn num(x: f64) -> String {
    if x.fract() == 0.0 && x.abs() < 1e15 { format!("{}", x as i64) } else { format!("{x}") }
}

// Typy opcji Orca (`ConfigOptionType`); 0x4000 = wektor.
const VECTOR: u16 = 0x4000;
const FLOAT: u16 = 1;
const INT: u16 = 2;
const STRING: u16 = 3;
const PERCENT: u16 = 4;
const FLOAT_OR_PERCENT: u16 = 5;
const POINT: u16 = 6;
const POINT3: u16 = 7;
const BOOL: u16 = 8;
const ENUM: u16 = 9;
const POINTS_GROUPS: u16 = 10;
const INTS_GROUPS: u16 = 11;

fn scalar(r: &mut Reader, base: u16) -> R<String> {
    Ok(match base {
        FLOAT => num(r.f64()?),
        INT => r.i32()?.to_string(),
        STRING => r.str()?,
        PERCENT => format!("{}%", num(r.f64()?)),
        FLOAT_OR_PERCENT => {
            let v = r.f64()?;
            let pct = r.u8()? != 0;
            format!("{}{}", num(v), if pct { "%" } else { "" })
        }
        POINT => format!("{}x{}", num(r.f64()?), num(r.f64()?)),
        POINT3 => format!("{}x{}x{}", num(r.f64()?), num(r.f64()?), num(r.f64()?)),
        BOOL => (if r.u8()? != 0 { "1" } else { "0" }).to_string(),
        t => return Err(i18n::tr!(".opc file: unknown option type {ty}", ty = t)),
    })
}

fn value(r: &mut Reader, t: u16, enums: &[String]) -> R<Value> {
    let base = t & !VECTOR;
    let vector = t & VECTOR != 0;
    if base == ENUM {
        let n = r.u32()?;
        let mut vals = Vec::with_capacity(n.min(64) as usize);
        for _ in 0..n {
            let i = r.u16()? as usize;
            let name = if i == 0 {
                r.i32()?.to_string()
            } else {
                enums.get(i).cloned().ok_or_else(|| i18n::tr!(".opc file: value index outside the dictionary"))?
            };
            vals.push(Value::String(name));
        }
        return Ok(if vector { Value::Array(vals) } else { vals.into_iter().next().unwrap_or(Value::Null) });
    }
    if vector && (base == POINTS_GROUPS || base == INTS_GROUPS) {
        // vector<vector<Vec2d>> / vector<vector<int>>: grupy rozdzielone `#`.
        let n = r.len()?;
        let mut groups = Vec::with_capacity(n.min(64));
        for _ in 0..n {
            let m = r.len()?;
            let items = (0..m)
                .map(|_| if base == POINTS_GROUPS { scalar(r, POINT) } else { scalar(r, INT) })
                .collect::<R<Vec<_>>>()?;
            groups.push(items.join(","));
        }
        return Ok(Value::Array(groups.into_iter().map(Value::String).collect()));
    }
    if vector {
        let n = r.len()?;
        let mut vals = Vec::with_capacity(n.min(1024));
        for _ in 0..n {
            vals.push(Value::String(scalar(r, base)?));
        }
        return Ok(Value::Array(vals));
    }
    Ok(Value::String(scalar(r, base)?))
}

/// Czyta plik `.opc`: producent i presety (każdy w postaci „różnicy” jak w pliku JSON).
pub fn read(bytes: &[u8]) -> R<(OpcVendor, Vec<OrcaPreset>)> {
    if bytes.len() < 20 || &bytes[..4] != MAGIC {
        return Err(i18n::tr!("this is not an OrcaSlicer profile file (.opc)"));
    }
    let mut r = Reader { d: &bytes[20..], p: 0 };
    let ver = r.u32()?;
    if ver != VERSION {
        return Err(i18n::tr!(
            "unsupported .opc file version ({version}, supported: {supported})",
            version = ver,
            supported = VERSION
        ));
    }
    let vendor_name = r.str()?;
    let vendor_version = r.str()?;
    let keys = r.strings()?;
    let n = r.len()?;
    let types: Vec<u16> = (0..n).map(|_| r.u16()).collect::<R<_>>()?;
    if types.len() != keys.len() {
        return Err(i18n::tr!(".opc file: key and type dictionaries differ in length"));
    }
    let enums = r.strings()?;

    // Mapa producentów (VendorProfile): interesują nas modele drukarek.
    let mut vendor =
        OpcVendor { name: vendor_name.clone(), full_name: String::new(), version: vendor_version, models: Vec::new() };
    for _ in 0..r.len()? {
        let _key = r.str()?;
        let (full_name, _id, _ver, _url, _changelog) = (r.str()?, r.str()?, r.str()?, r.str()?, r.str()?);
        if vendor.full_name.is_empty() {
            vendor.full_name = full_name;
        }
        for _ in 0..r.len()? {
            let id = r.str()?;
            let name = r.str()?;
            let _model_id = r.str()?;
            let _technology = r.u8()?;
            let family = r.str()?;
            let variants = r.strings()?;
            let _default_materials = r.strings()?;
            let _not_supported_beds = r.strings()?;
            for _ in 0..9 {
                r.str()?; // pliki stołu, tekstury, hotend
            }
            vendor.models.push(OpcModel { id, name, family, variants });
        }
        let _default_filaments = r.strings()?;
        let _default_sla = r.strings()?;
    }

    let mut presets = Vec::new();
    for kind in [Kind::Process, Kind::Filament, Kind::Machine] {
        for _ in 0..r.u32()? {
            let name = r.str()?;
            let _sub_path = r.str()?;
            let mut config = IndexMap::new();
            for _ in 0..r.u32()? {
                let idx = r.u16()? as usize;
                let key = keys.get(idx).ok_or_else(|| i18n::tr!(".opc file: key index outside the dictionary"))?;
                config.insert(key.clone(), value(&mut r, types[idx], &enums)?);
            }
            let inherits = r.str()?;
            let includes = r.strings()?;
            let _description = r.str()?;
            let instantiation = r.str()?;
            let _setting_id = r.str()?;
            let _filament_id = r.str()?;
            let renamed_from = r.strings()?;
            presets.push(OrcaPreset {
                app: super::App::Orca,
                kind,
                name,
                inherits: (!inherits.is_empty()).then_some(inherits),
                includes,
                instantiable: instantiation != "false",
                vendor: vendor_name.clone(),
                user: false,
                renamed_from,
                config,
            });
        }
    }
    Ok((vendor, presets))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimalny plik `.opc` złożony ręcznie wg formatu.
    pub(crate) fn sample() -> Vec<u8> {
        let mut b = Vec::new();
        let s = |b: &mut Vec<u8>, x: &str| {
            b.extend((x.len() as u64).to_le_bytes());
            b.extend(x.as_bytes());
        };
        b.extend(2u32.to_le_bytes());
        s(&mut b, "Acme");
        s(&mut b, "1.0.0");
        // słownik: layer_height (float), nozzle_diameter (floats), sparse_infill_density (percent), gcode_flavor (enum)
        let keys = ["layer_height", "nozzle_diameter", "sparse_infill_density", "gcode_flavor", "machine_start_gcode"];
        b.extend((keys.len() as u64).to_le_bytes());
        for k in keys {
            s(&mut b, k);
        }
        b.extend((keys.len() as u64).to_le_bytes());
        for t in [FLOAT, FLOAT | VECTOR, PERCENT, ENUM, STRING] {
            b.extend(t.to_le_bytes());
        }
        b.extend(2u64.to_le_bytes());
        s(&mut b, "");
        s(&mut b, "klipper");
        // producenci: jeden, jeden model
        b.extend(1u64.to_le_bytes());
        s(&mut b, "Acme");
        for x in ["Acme", "Acme", "1.0.0", "", ""] {
            s(&mut b, x);
        }
        b.extend(1u64.to_le_bytes());
        s(&mut b, "Acme One");
        s(&mut b, "Acme One");
        s(&mut b, "");
        b.push(0);
        s(&mut b, "Acme");
        b.extend(1u64.to_le_bytes());
        s(&mut b, "0.4");
        b.extend(0u64.to_le_bytes());
        b.extend(0u64.to_le_bytes());
        for _ in 0..9 {
            s(&mut b, "");
        }
        b.extend(0u64.to_le_bytes());
        b.extend(0u64.to_le_bytes());
        let entry = |b: &mut Vec<u8>, name: &str, inherits: &str, opts: &dyn Fn(&mut Vec<u8>), n: u32| {
            s(b, name);
            s(b, "");
            b.extend(n.to_le_bytes());
            opts(b);
            s(b, inherits);
            b.extend(0u64.to_le_bytes());
            s(b, "");
            s(b, "true");
            s(b, "");
            s(b, "");
            b.extend(0u64.to_le_bytes());
        };
        // proces
        b.extend(1u32.to_le_bytes());
        entry(
            &mut b,
            "0.20mm Acme",
            "",
            &|b| {
                b.extend(0u16.to_le_bytes());
                b.extend(0.2f64.to_le_bytes());
                b.extend(2u16.to_le_bytes());
                b.extend(15.0f64.to_le_bytes());
            },
            2,
        );
        // filament: brak
        b.extend(0u32.to_le_bytes());
        // drukarka
        b.extend(1u32.to_le_bytes());
        entry(
            &mut b,
            "Acme One 0.4",
            "",
            &|b| {
                b.extend(1u16.to_le_bytes());
                b.extend(1u64.to_le_bytes());
                b.extend(0.4f64.to_le_bytes());
                b.extend(3u16.to_le_bytes());
                b.extend(1u32.to_le_bytes());
                b.extend(1u16.to_le_bytes());
                b.extend(4u16.to_le_bytes());
                s(b, "START_PRINT EXTRUDER_TEMP=[nozzle_temperature_initial_layer]");
            },
            3,
        );
        b.extend(0u64.to_le_bytes());
        let mut file = Vec::new();
        file.extend(MAGIC);
        file.extend(VERSION.to_le_bytes());
        file.extend((b.len() as u64).to_le_bytes());
        file.extend(0u32.to_le_bytes());
        file.extend(b);
        file
    }

    #[test]
    fn reads_vendor_models_and_presets() {
        let (v, presets) = read(&sample()).unwrap();
        assert_eq!(v.name, "Acme");
        assert_eq!(v.models[0].variants, ["0.4"]);
        assert_eq!(presets.len(), 2);
        let pr = presets.iter().find(|p| p.kind == Kind::Process).unwrap();
        assert_eq!(pr.config["layer_height"], "0.2");
        assert_eq!(pr.config["sparse_infill_density"], "15%");
        let m = presets.iter().find(|p| p.kind == Kind::Machine).unwrap();
        assert_eq!(m.config["nozzle_diameter"], serde_json::json!(["0.4"]));
        assert_eq!(m.config["gcode_flavor"], "klipper");
    }

    #[test]
    fn rejects_other_files() {
        assert!(read(b"PK\x03\x04 nie to").is_err());
        let mut f = sample();
        f.truncate(60);
        assert!(read(&f).is_err());
    }
}
