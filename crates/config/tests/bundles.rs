// SPDX-License-Identifier: AGPL-3.0-or-later
//! Pakiety presetów producentów: indeks, wersje, archiwa, instalacja do pamięci, wybór źródła.

use config::bundles::{
    self, INDEX_FILE, IndexEntry, ProfilesIndex, VENDOR_META, available_updates, build_bundles, compare_versions,
    extract_bundle, install_bundle, is_newer, load_system, pack_vendor_dir, parse_index, resolve_url, sha256_hex,
    system_sources,
};
use config::{PresetLibrary, Schema};
use std::cmp::Ordering;
use std::io::Write;
use std::path::{Path, PathBuf};

fn repo_profiles() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../profiles")
}

/// Mała kopia wbudowanych presetów (generic + Bambu, Creality, Prusa) z wersjami pakietów
/// producentów 1.0.0 – testy aktualizacji nie zależą od wersji ani rozmiaru biblioteki.
fn small_profiles(tmp: &Tmp) -> PathBuf {
    let root = tmp.0.join("bundled");
    if !root.exists() {
        for v in ["generic", "bambu", "creality", "prusa"] {
            copy_dir(&repo_profiles().join(v), &root.join(v));
        }
        for v in ["bambu", "creality", "prusa"] {
            set_version(&root.join(v), v, "1.0.0");
        }
    }
    root
}

struct Tmp(PathBuf);
impl Tmp {
    fn new(tag: &str) -> Self {
        let d = std::env::temp_dir().join(format!("plyline-bundles-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            copy_dir(&p, &to.join(e.file_name()));
        } else {
            std::fs::copy(&p, to.join(e.file_name())).unwrap();
        }
    }
}

fn set_version(dir: &Path, vendor: &str, version: &str) {
    let text = format!("{{\"vendor\": \"{vendor}\", \"version\": \"{version}\", \"changelog\": \"v{version}\"}}");
    std::fs::write(dir.join(VENDOR_META), text).unwrap();
}

fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    let mut z = zip::ZipWriter::new(&mut buf);
    let opt = zip::write::SimpleFileOptions::default();
    for (name, data) in entries {
        z.start_file(*name, opt).unwrap();
        z.write_all(data).unwrap();
    }
    z.finish().unwrap();
    buf.into_inner()
}

fn entry_for(id: &str, version: &str, bytes: &[u8]) -> IndexEntry {
    IndexEntry {
        id: id.into(),
        name: None,
        version: version.into(),
        url: format!("{id}-{version}.zip"),
        sha256: sha256_hex(bytes),
        size: bytes.len() as u64,
        changelog: String::new(),
        min_app_version: None,
    }
}

#[test]
fn version_comparison() {
    assert_eq!(compare_versions("1.0.1", "1.0.0"), Some(Ordering::Greater));
    assert_eq!(compare_versions("1.10", "1.9.9"), Some(Ordering::Greater));
    assert_eq!(compare_versions("v2", "2.0.0"), Some(Ordering::Equal));
    assert_eq!(compare_versions("1.0.0-beta", "1.0.0"), Some(Ordering::Equal));
    assert_eq!(compare_versions("1.0", "x"), None);
    assert!(is_newer("1.0.0", None));
    assert!(!is_newer("1.0.0", Some("1.0.0")));
    assert!(!is_newer("garbage", None));
    // Ograniczenia: najwyżej 4 części, każda najwyżej 9999, same cyfry.
    assert!(bundles::parse_version("1.2.3.4").is_some());
    assert!(bundles::parse_version("1.2.3.4.5").is_none());
    assert!(bundles::parse_version("9999.1").is_some());
    assert!(bundles::parse_version("10000").is_none());
    assert!(bundles::parse_version("18446744073709551616").is_none());
    assert!(bundles::parse_version("1.+2").is_none());
    assert!(bundles::parse_version("1..2").is_none());
}

#[test]
fn index_parsing() {
    let sha = "a".repeat(64);
    let ok = format!(
        r#"{{"format":"plyline-profiles-index","version":2,"generated":1700000000,"vendors":[
            {{"id":"prusa","version":"1.0.1","url":"prusa-1.0.1.zip","sha256":"{sha}","size":10,"changelog":"New MK4S values"}},
            {{"id":"bambu","version":"1.2","url":"https://example.com/b.zip","sha256":"{sha}","size":10,"min_app_version":"9.0.0"}}
        ]}}"#
    );
    let index = parse_index(&ok).unwrap();
    assert_eq!(index.vendors.len(), 2);
    assert_eq!(index.vendors[0].changelog, "New MK4S values");

    let bad = |s: &str| parse_index(s).is_err();
    assert!(bad("{}"));
    assert!(bad(r#"{"format":"other","version":1,"vendors":[]}"#));
    assert!(bad(r#"{"format":"plyline-profiles-index","version":1,"vendors":[]}"#));
    assert!(bad(r#"{"format":"plyline-profiles-index","version":2,"vendors":[]}"#));
    assert!(bad(r#"{"format":"plyline-profiles-index","version":2,"generated":0,"vendors":[]}"#));
    let v = |id: &str, ver: &str, sha: &str, size: u64| {
        format!(
            r#"{{"format":"plyline-profiles-index","version":2,"generated":1700000000,"vendors":[{{"id":"{id}","version":"{ver}","url":"a.zip","sha256":"{sha}","size":{size}}}]}}"#
        )
    };
    assert!(!bad(&v("prusa", "1.0", &sha, 1)));
    assert!(bad(&v("../x", "1.0", &sha, 1)));
    assert!(bad(&v("Prusa", "1.0", &sha, 1)));
    assert!(bad(&v("prusa", "new", &sha, 1)));
    assert!(bad(&v("prusa", "1.0", "abc", 1)));
    assert!(bad(&v("prusa", "1.0", &sha, 0)));
    assert!(bad(&v("prusa", "1.0", &sha, 1 << 40)));

    // Katalog drukarek w indeksie: opcjonalny (starsze wydania go nie mają), sprawdzany jak
    // archiwa; nieznane pola są pomijane (starsze aplikacje czytają nowsze indeksy).
    assert_eq!(index.catalog, None);
    let with_catalog = |extra: &str| {
        format!(
            r#"{{"format":"plyline-profiles-index","version":2,"generated":1700000000,"future_field":1,"vendors":[],{extra}}}"#
        )
    };
    let parsed = parse_index(&with_catalog(&format!(
        r#""catalog":{{"url":"printer-catalog.json","sha256":"{sha}","size":1234}}"#
    )))
    .unwrap();
    assert_eq!(parsed.catalog.as_ref().map(|c| c.size), Some(1234));
    assert!(bad(&with_catalog(r#""catalog":{"url":"c.json","sha256":"abc","size":10}"#)));
    assert!(bad(&with_catalog(&format!(r#""catalog":{{"url":"c.json","sha256":"{sha}","size":0}}"#))));
    assert!(bad(&with_catalog(&format!(r#""catalog":{{"url":"c.json","sha256":"{sha}","size":1099511627776}}"#))));
    assert!(bad(&with_catalog(&format!(r#""catalog":{{"url":" ","sha256":"{sha}","size":10}}"#))));

    // Dostępne aktualizacje: nowsze od zainstalowanej wersji, z pominięciem zbyt nowych dla aplikacji.
    let tmp = Tmp::new("index");
    let installed = system_sources(&small_profiles(&tmp), None);
    let ups = available_updates(&index, &installed, "0.1.0");
    assert_eq!(ups.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["prusa"]);
    assert_eq!(available_updates(&index, &installed, "9.0.0").len(), 2);
}

#[test]
fn url_resolution() {
    let idx = "https://github.com/o/r/releases/latest/download/profiles-index.json";
    assert_eq!(
        resolve_url(idx, "prusa-1.0.1.zip").unwrap(),
        "https://github.com/o/r/releases/latest/download/prusa-1.0.1.zip"
    );
    // Bezwzględny adres tylko na tym samym serwerze i tym samym schemacie.
    assert!(resolve_url(idx, "https://cdn.example.com/p.zip").is_err());
    assert_eq!(resolve_url(idx, "https://GitHub.com/o/r/p.zip").unwrap(), "https://GitHub.com/o/r/p.zip");
    assert!(resolve_url(idx, "http://github.com/o/r/p.zip").is_err());
    assert!(resolve_url(idx, "https://github.com@evil.com/p.zip").is_err());
    assert!(resolve_url(idx, "https://github.com.evil.com/p.zip").is_err());
    assert!(resolve_url(idx, "p.zip?x=1").is_err());
    assert!(resolve_url(idx, "%2e%2e/p.zip").is_err());
    assert_eq!(bundles::signature_url(idx), format!("{idx}.sig"));
    assert_eq!(bundles::signature_url("https://h/i.json?t=1"), "https://h/i.json.sig?t=1");
    assert_eq!(resolve_url("file:///C:/mirror/profiles-index.json", "a.zip").unwrap(), "file:///C:/mirror/a.zip");
    assert!(resolve_url(idx, "../../evil.zip").is_err());
    assert!(resolve_url(idx, "/abs.zip").is_err());
    assert!(resolve_url(idx, "ftp://x/a.zip").is_err());
    assert!(resolve_url(idx, "javascript://x").is_err());
    assert!(resolve_url(idx, "file:///etc/passwd").is_err());
    assert!(resolve_url("file:///m/profiles-index.json", "file:///m/a.zip").is_ok());
}

#[test]
fn archive_safety() {
    let tmp = Tmp::new("safety");
    let preset = br#"{"schema":1,"id":"x","type":"process","name":"x"}"#;
    let reject = |bytes: Vec<u8>, tag: &str| {
        let dest = tmp.0.join(tag);
        std::fs::create_dir_all(&dest).unwrap();
        let r = extract_bundle(&bytes, &dest);
        assert!(r.is_err(), "{tag} should be rejected");
        assert!(!tmp.0.join("evil.json").exists());
    };
    reject(zip_of(&[("../evil.json", preset)]), "dotdot");
    reject(zip_of(&[("a/../../evil.json", preset)]), "nested-dotdot");
    reject(zip_of(&[("/evil.json", preset)]), "absolute");
    reject(zip_of(&[("C:/evil.json", preset)]), "drive");
    reject(zip_of(&[("a\\..\\evil.json", preset)]), "backslash");
    reject(zip_of(&[("run.sh", b"echo")]), "not-json");
    reject(zip_of(&[(".hidden.json", preset)]), "hidden");
    reject(zip_of(&[("a.json", preset), ("A.json", preset)]), "case-duplicate");
    // Nazwy urządzeń Windows (także z rozszerzeniem), kropka/spacja na końcu, znaki spoza zestawu.
    for (i, name) in ["con.json", "NUL.json", "aux", "printer/com1.json", "lpt9.x.json", "CON .json"].iter().enumerate()
    {
        reject(zip_of(&[(name, preset)]), &format!("reserved{i}"));
    }
    reject(zip_of(&[("a.json.", preset)]), "trailing-dot");
    reject(zip_of(&[("a.json ", preset)]), "trailing-space");
    reject(zip_of(&[("printer./a.json", preset)]), "dir-trailing-dot");
    reject(zip_of(&[("zażółć.json", preset)]), "non-ascii");
    reject(zip_of(&[("a:b.json", preset)]), "colon");
    reject(zip_of(&[("a\u{202e}nosj.json", preset)]), "bidi");
    reject(zip_of(&[("a/b/c/d/e/f/g/h/i.json", preset)]), "too-deep");
    assert!(bundles::safe_entry_path("com10.json").is_some());
    assert!(bundles::safe_entry_path("console.json").is_some());
    assert!(bundles::safe_entry_path("a/b/c/d/e/f/g/h.json").is_some());
    reject(b"not a zip".to_vec(), "garbage");
    let big = vec![b' '; (bundles::MAX_ENTRY_SIZE + 1) as usize];
    reject(zip_of(&[("big.json", &big)]), "oversized");

    let link = {
        let mut buf = std::io::Cursor::new(Vec::new());
        let mut z = zip::ZipWriter::new(&mut buf);
        z.add_symlink("link.json", "../../etc/passwd", zip::write::SimpleFileOptions::default()).unwrap();
        z.finish().unwrap();
        buf.into_inner()
    };
    reject(link, "symlink");
    // Obrazki modeli: tylko z sygnaturą PNG/JPEG/WebP i do MAX_IMAGE_SIZE.
    let png: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x60\0\0\0\x40\x08\x06\0\0\0";
    assert_eq!(bundles::image_size(png), Some((96, 64)));
    let mut bomb = png.to_vec();
    bomb[16..20].copy_from_slice(&40_000u32.to_be_bytes());
    reject(zip_of(&[("cover/a.png", &bomb)]), "png-bomb");
    // JPEG (SOF0 po segmencie APP0) i WebP (VP8X): wymiary z nagłówka.
    let jpeg =
        [&[0xff, 0xd8, 0xff, 0xe0, 0, 4, 0, 0][..], &[0xff, 0xc0, 0, 11, 8, 0x02, 0x58, 0x03, 0x20, 1, 0, 0]].concat();
    assert_eq!(bundles::image_size(&jpeg), Some((800, 600)));
    reject(zip_of(&[("cover/a.jpg", &jpeg)]), "jpeg-too-large");
    let mut webp = b"RIFF\0\0\0\0WEBPVP8X\0\0\0\0\0\0\0\0".to_vec();
    webp.extend_from_slice(&[99, 0, 0, 49, 0, 0]);
    assert_eq!(bundles::image_size(&webp), Some((100, 50)));
    reject(zip_of(&[("cover/a.png", b"<svg/>")]), "fake-png");
    reject(zip_of(&[("cover/a.svg", b"<svg/>")]), "svg");
    let mut big_png = png.to_vec();
    big_png.resize((bundles::MAX_IMAGE_SIZE + 1) as usize, 0);
    reject(zip_of(&[("cover/a.png", &big_png)]), "oversized-png");

    let dest = tmp.0.join("ok");
    std::fs::create_dir_all(&dest).unwrap();
    assert_eq!(extract_bundle(&zip_of(&[("process/x.json", preset), ("cover/x.png", png)]), &dest).unwrap(), 2);
    assert!(dest.join("process/x.json").is_file());
    assert!(dest.join("cover/x.png").is_file());
}

#[test]
fn cache_overrides_bundled_only_when_newer() {
    let tmp = Tmp::new("override");
    let bundled = small_profiles(&tmp);
    let cache = tmp.0.join("cache");

    // Nowsza wersja w pamięci – używana.
    copy_dir(&bundled.join("prusa"), &cache.join("prusa"));
    set_version(&cache.join("prusa"), "prusa", "1.0.1");
    bundles::write_manifest(&cache, "prusa", "1.0.1", &"a".repeat(64)).unwrap();
    // Starsza – pomijana.
    copy_dir(&bundled.join("bambu"), &cache.join("bambu"));
    set_version(&cache.join("bambu"), "bambu", "0.9.0");
    bundles::write_manifest(&cache, "bambu", "0.9.0", &"a".repeat(64)).unwrap();
    // Niezgodny identyfikator – pomijany.
    copy_dir(&bundled.join("creality"), &cache.join("creality"));
    set_version(&cache.join("creality"), "other", "9.0.0");
    bundles::write_manifest(&cache, "creality", "9.0.0", &"a".repeat(64)).unwrap();

    let sources = system_sources(&bundled, Some(&cache));
    let get = |v: &str| sources.iter().find(|s| s.vendor == v).unwrap();
    assert!(get("prusa").from_cache);
    assert_eq!(get("prusa").version.as_deref(), Some("1.0.1"));
    assert_eq!(get("prusa").bundled_version.as_deref(), Some("1.0.0"));
    assert!(!get("bambu").from_cache);
    assert_eq!(get("bambu").version.as_deref(), Some("1.0.0"));
    assert_eq!(get("bambu").cached_version.as_deref(), Some("0.9.0"));
    assert!(!get("creality").from_cache);
    assert!(get("creality").cache_error.is_some());
    assert!(get("prusa").cache_error.is_none());

    let mut lib = PresetLibrary::new();
    let (_, diags) = load_system(&mut lib, &bundled, Some(&cache));
    assert_eq!(diags.len(), 1, "{diags:?}");
    assert!(diags[0].message.contains("creality"), "{diags:?}");
    let path = lib.get("prusa.mk4s.0.4").unwrap().path.clone().unwrap();
    assert!(path.starts_with(&cache), "{}", path.display());
    let path = lib.get("bambu.a1.0.4").unwrap().path.clone().unwrap();
    assert!(path.starts_with(&bundled));
}

#[test]
fn install_verifies_and_switches_atomically() {
    let tmp = Tmp::new("install");
    let bundled = small_profiles(&tmp);
    let cache = tmp.0.join("cache");
    let schema = Schema::builtin();

    let src = tmp.0.join("src-prusa");
    copy_dir(&bundled.join("prusa"), &src);
    set_version(&src, "prusa", "1.0.1");
    let bytes = pack_vendor_dir(&src).unwrap();
    let entry = entry_for("prusa", "1.0.1", &bytes);

    // Zła suma kontrolna.
    let mut wrong = entry.clone();
    wrong.sha256 = "0".repeat(64);
    let err = install_bundle(&cache, &bundled, &wrong, &bytes, schema).unwrap_err();
    assert!(err.contains("SHA-256"), "{err}");
    assert!(!cache.join("prusa").exists());
    // Zły rozmiar.
    let mut short = entry.clone();
    short.size += 1;
    assert!(install_bundle(&cache, &bundled, &short, &bytes, schema).is_err());
    // Wersja w archiwum inna niż w indeksie.
    let other = IndexEntry { version: "1.0.2".into(), ..entry.clone() };
    assert!(install_bundle(&cache, &bundled, &other, &bytes, schema).is_err());

    let meta = install_bundle(&cache, &bundled, &entry, &bytes, schema).unwrap();
    assert_eq!(meta.version, "1.0.1");
    let s = system_sources(&bundled, Some(&cache));
    assert!(s.iter().any(|s| s.vendor == "prusa" && s.from_cache));

    // Preset z błędem schematu – odrzucony, poprzednia wersja zostaje.
    let broken = tmp.0.join("src-broken");
    copy_dir(&src, &broken);
    set_version(&broken, "prusa", "1.0.2");
    let printer = broken.join("printer/prusa.mk4s.0.4.json");
    let text = std::fs::read_to_string(&printer).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    json["settings"]["nozzle_diameter"] = serde_json::json!("wide");
    std::fs::write(&printer, json.to_string()).unwrap();
    let bytes2 = pack_vendor_dir(&broken).unwrap();
    let entry2 = entry_for("prusa", "1.0.2", &bytes2);
    assert!(install_bundle(&cache, &bundled, &entry2, &bytes2, schema).is_err());
    assert_eq!(bundles::read_vendor_meta(&cache.join("prusa")).unwrap().version, "1.0.1");
    // Bez katalogów tymczasowych.
    let leftovers: Vec<_> = std::fs::read_dir(&cache).unwrap().flatten().map(|e| e.file_name()).collect();
    let mut leftovers: Vec<String> = leftovers.into_iter().map(|n| n.to_string_lossy().into_owned()).collect();
    leftovers.sort();
    assert_eq!(leftovers, ["prusa", "prusa.manifest.json"]);

    // Archiwum bez presetów albo bez _vendor.json.
    let empty = zip_of(&[(VENDOR_META, br#"{"vendor":"prusa","version":"2.0"}"#)]);
    assert!(install_bundle(&cache, &bundled, &entry_for("prusa", "2.0", &empty), &empty, schema).is_err());
    let nometa = zip_of(&[("printer/x.json", br#"{"schema":1,"id":"x","type":"printer","name":"x"}"#)]);
    assert!(install_bundle(&cache, &bundled, &entry_for("prusa", "2.0", &nometa), &nometa, schema).is_err());
}

#[test]
fn bundle_tool_output() {
    let tmp = Tmp::new("build");
    let bundled = small_profiles(&tmp);
    let out = tmp.0.join("out");
    let index = build_bundles(&bundled, &out, None, 1_700_000_000).unwrap();
    let ids: Vec<&str> = index.vendors.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["bambu", "creality", "generic", "prusa"]);
    let text = std::fs::read_to_string(out.join(INDEX_FILE)).unwrap();
    let parsed: ProfilesIndex = parse_index(&text).unwrap();
    assert_eq!(parsed, index);
    for e in &index.vendors {
        let bytes = std::fs::read(out.join(&e.url)).unwrap();
        assert_eq!(bytes.len() as u64, e.size);
        assert_eq!(sha256_hex(&bytes), e.sha256);
        assert!(!e.changelog.is_empty());
        // Archiwum da się zainstalować (wersja równa wbudowanej, ale instalacja i tak przechodzi walidację).
        let cache = tmp.0.join("cache");
        install_bundle(&cache, &bundled, e, &bytes, Schema::builtin()).unwrap();
    }
    // Katalog drukarek wskazany w indeksie (suma i rozmiar zgodne z plikiem).
    let c = index.catalog.as_ref().expect("catalog in the index");
    assert_eq!(c.url, config::catalog::CATALOG_FILE);
    let bytes = std::fs::read(out.join(&c.url)).unwrap();
    assert_eq!((bytes.len() as u64, sha256_hex(&bytes)), (c.size, c.sha256.clone()));
    config::catalog::verify_catalog(&bytes, c).unwrap();
    // Deterministyczne archiwa.
    let again = build_bundles(&bundled, &tmp.0.join("again"), Some("https://x/y/"), 1_700_000_001).unwrap();
    assert_eq!(again.vendors[0].sha256, index.vendors[0].sha256);
    assert_eq!(again.vendors[0].url, format!("https://x/y/{}", index.vendors[0].url));
    assert_eq!(again.catalog.as_ref().unwrap().url, "https://x/y/printer-catalog.json");
    assert_eq!(again.catalog.as_ref().unwrap().sha256, index.catalog.as_ref().unwrap().sha256);
}

#[test]
fn release_catalog_lists_printer_models_per_package() {
    use config::catalog::{merge, package_catalog, parse_catalog};
    let tmp = Tmp::new("catalog");
    let bundled = small_profiles(&tmp);
    let file = package_catalog(&bundled);
    let ids: Vec<&str> = file.packages.iter().map(|p| p.id.as_str()).collect();
    // generic nie ma drukarek do wybrania.
    assert_eq!(ids, ["bambu", "creality", "prusa"]);
    // Liczby drukarek = drukarki do wybrania w pakiecie.
    let sources = system_sources(&bundled, None);
    let mut lib = PresetLibrary::new();
    bundles::load_printers(&mut lib, &bundled, &sources);
    for p in &file.packages {
        let n = lib
            .of_kind(config::PresetType::Printer)
            .filter(|x| x.file.instantiable && x.file.id.starts_with(&format!("{}.", p.id)))
            .count();
        assert_eq!(p.counts().0, n, "{}", p.id);
        assert_eq!(p.version, "1.0.0");
    }
    // Po wczytaniu: każdy model wskazuje pakiet do pobrania, bez obrazków.
    let parsed = parse_catalog(&serde_json::to_vec(&file).unwrap()).unwrap();
    let creality = parsed.packages.iter().find(|p| p.id == "creality").unwrap();
    let k1 = creality
        .vendors
        .iter()
        .flat_map(|v| &v.models)
        .find(|m| m.nozzles.iter().any(|n| n.printer == "creality.k1.0.4"));
    let k1 = k1.expect("K1 in the catalog");
    assert_eq!((k1.download.as_deref(), k1.cover), (Some("creality"), false));
    // Scalenie z zainstalowanymi: model już zainstalowany ma pierwszeństwo.
    let installed = vec![config::catalog::CatalogVendor {
        name: creality.vendors[0].name.clone(),
        models: vec![config::catalog::CatalogModel { download: None, ..k1.clone() }],
    }];
    let merged = merge(&installed, creality.vendors.clone());
    let same: Vec<_> = merged.iter().flat_map(|v| &v.models).filter(|m| m.id == k1.id).collect();
    assert_eq!(same.len(), 1);
    assert_eq!(same[0].download, None);
    assert_eq!(merged.iter().flat_map(|v| &v.models).count(), creality.counts().1);
}

#[test]
fn catalog_validation_rejects_bad_files() {
    use config::catalog::{parse_catalog, verify_catalog};
    let doc = |pkg: &str, model: &str, nozzle: &str| {
        format!(
            r#"{{"format":"plyline-printer-catalog","version":1,"packages":[{{"id":"{pkg}","version":"1.0.0","vendors":[
                {{"name":"Acme","models":[{{"id":"{model}","model":"Acme One","cover":true,"nozzles":[{nozzle}]}}]}}]}}]}}"#
        )
    };
    let good_nozzle = r#"{"nozzle":0.4,"printer":"acme.one.0.4","name":"Acme One 0.4"}"#;
    let ok = parse_catalog(doc("acme", "acme.model.one", good_nozzle).as_bytes()).unwrap();
    let m = &ok.packages[0].vendors[0].models[0];
    // Obrazek z katalogu nie jest znany (pakiet niezainstalowany).
    assert!(!m.cover && m.download.as_deref() == Some("acme"));
    let bad = |s: String| parse_catalog(s.as_bytes()).is_err();
    assert!(bad(doc("../acme", "acme.model.one", good_nozzle)));
    assert!(bad(doc("acme", "../../etc/passwd", good_nozzle)));
    assert!(bad(doc("acme", "acme model", good_nozzle)));
    assert!(bad(doc("acme", "acme.model.one", "")));
    assert!(bad(doc("acme", "acme.model.one", r#"{"nozzle":-1,"printer":"a.b","name":"x"}"#)));
    assert!(bad(doc("acme", "acme.model.one", r#"{"nozzle":0.4,"printer":"a/b","name":"x"}"#)));
    assert!(bad(doc(
        "acme",
        "acme.model.one",
        &format!(r#"{{"nozzle":0.4,"printer":"a.b","name":"{}"}}"#, "x".repeat(300))
    )));
    assert!(bad(doc("acme", "acme.model.one", good_nozzle).replace("plyline-printer-catalog", "other")));
    assert!(bad(doc("acme", "acme.model.one", good_nozzle).replace(r#""version":1"#, r#""version":2"#)));
    assert!(bad("not json".into()));
    let twice = doc("acme", "acme.model.one", good_nozzle)
        .replace(r#""packages":["#, r#""packages":[{"id":"acme","version":"1.0.0","vendors":[]},"#);
    assert!(bad(twice));
    // Suma i rozmiar z indeksu.
    let bytes = doc("acme", "acme.model.one", good_nozzle).into_bytes();
    let r = bundles::CatalogRef { url: "c.json".into(), sha256: sha256_hex(&bytes), size: bytes.len() as u64 };
    assert!(verify_catalog(&bytes, &r).is_ok());
    assert!(verify_catalog(&bytes, &bundles::CatalogRef { size: r.size + 1, ..r.clone() }).is_err());
    let err = verify_catalog(&bytes, &bundles::CatalogRef { sha256: "0".repeat(64), ..r }).unwrap_err();
    assert!(err.contains("SHA-256"), "{err}");
}

#[test]
fn unresolved_user_presets_get_a_warning_not_removed() {
    let tmp = Tmp::new("unresolved");
    let bundled = small_profiles(&tmp);
    let user = tmp.0.join("user");
    for i in 0..bundles::MAX_UNRESOLVED_LISTED + 3 {
        write_json(
            &user.join(format!("filament/u{i}.json")),
            serde_json::json!({"schema": 1, "id": format!("user.u{i}"), "type": "filament", "name": format!("Mine {i}"),
                "inherits": "elegoo.filament.pla"}),
        );
    }
    let (lib, _, diags) = bundles::load_library_selected(&bundled, None, Some(&user), None, &[]);
    assert_eq!(
        lib.iter().filter(|p| p.file.origin == config::Origin::User).count(),
        bundles::MAX_UNRESOLVED_LISTED + 3
    );
    let warnings: Vec<_> = diags.iter().filter(|d| d.severity == config::Severity::Warning).collect();
    assert_eq!(warnings.len(), bundles::MAX_UNRESOLVED_LISTED + 1, "{warnings:?}");
    assert!(warnings[0].message.contains("elegoo.filament.pla") && warnings[0].message.contains("Mine 0"));
    assert!(warnings.last().unwrap().message.contains('3'));
    let missing = bundles::missing_packages(&lib, &system_sources(&bundled, None), None, &[]);
    assert_eq!(missing.len(), 1);
    assert_eq!((missing[0].id.as_str(), missing[0].needed_by.len()), ("elegoo", bundles::MAX_UNRESOLVED_LISTED + 3));
    // Przedrostki, które nie są pakietami producentów, nie są brakującymi pakietami.
    write_json(
        &user.join("filament/o.json"),
        serde_json::json!({"schema": 1, "id": "user.o", "type": "filament", "name": "O", "inherits": "orca.filament.gone"}),
    );
    let (lib, _, diags) = bundles::load_library_selected(&bundled, None, Some(&user), None, &[]);
    let missing = bundles::missing_packages(&lib, &system_sources(&bundled, None), None, &[]);
    assert_eq!(missing.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["elegoo"]);
    // …i nie dostają ostrzeżenia „pobierz presety producenta”.
    assert!(!diags.iter().any(|d| d.message.contains("orca.filament.gone")), "{diags:?}");
}

#[test]
fn cache_manifest_detects_tampering_and_reset() {
    let tmp = Tmp::new("manifest");
    let bundled = small_profiles(&tmp);
    let cache = tmp.0.join("cache");
    let src = tmp.0.join("src");
    copy_dir(&bundled.join("prusa"), &src);
    set_version(&src, "prusa", "1.0.1");
    let bytes = pack_vendor_dir(&src).unwrap();
    install_bundle(&cache, &bundled, &entry_for("prusa", "1.0.1", &bytes), &bytes, Schema::builtin()).unwrap();
    let m: bundles::CacheManifest =
        serde_json::from_str(&std::fs::read_to_string(bundles::manifest_path(&cache, "prusa")).unwrap()).unwrap();
    assert_eq!(m.archive_sha256, sha256_hex(&bytes));
    assert!(m.files.contains_key(VENDOR_META));
    assert!(bundles::verify_cached(&cache, "prusa").is_ok());

    // Zmieniony plik po instalacji – pakiet pomijany, używany wbudowany.
    let printer = cache.join("prusa/printer/prusa.mk4s.0.4.json");
    let mut text = std::fs::read_to_string(&printer).unwrap();
    text.push(' ');
    std::fs::write(&printer, text).unwrap();
    let (sources, problems) = bundles::system_sources_checked(&bundled, Some(&cache));
    let prusa = sources.iter().find(|s| s.vendor == "prusa").unwrap();
    assert!(!prusa.from_cache);
    assert!(prusa.cache_error.is_some());
    assert_eq!(problems.len(), 1);
    // Dodatkowy plik – też.
    install_bundle(&cache, &bundled, &entry_for("prusa", "1.0.1", &bytes), &bytes, Schema::builtin()).unwrap();
    assert!(system_sources(&bundled, Some(&cache)).iter().any(|s| s.vendor == "prusa" && s.from_cache));
    std::fs::write(cache.join("prusa/printer/extra.json"), "{}").unwrap();
    assert!(bundles::verify_cached(&cache, "prusa").is_err());
    // Brak manifestu – pomijany.
    std::fs::remove_file(cache.join("prusa/printer/extra.json")).unwrap();
    std::fs::remove_file(bundles::manifest_path(&cache, "prusa")).unwrap();
    assert!(bundles::verify_cached(&cache, "prusa").is_err());

    // Powrót do wersji wbudowanej.
    bundles::write_manifest(&cache, "prusa", "1.0.1", &sha256_hex(&bytes)).unwrap();
    assert!(bundles::remove_cached(&cache, "prusa").unwrap());
    assert!(!cache.join("prusa").exists());
    assert!(!bundles::manifest_path(&cache, "prusa").exists());
    assert!(!bundles::remove_cached(&cache, "prusa").unwrap());
    assert!(bundles::remove_cached(&cache, "../x").is_err());
}

#[test]
fn freshness_blocks_rollback() {
    let entry = |id: &str, v: &str| IndexEntry {
        id: id.into(),
        name: None,
        version: v.into(),
        url: "a.zip".into(),
        sha256: "a".repeat(64),
        size: 1,
        changelog: String::new(),
        min_app_version: None,
    };
    let index = |generated: u64, vendors: Vec<IndexEntry>| ProfilesIndex {
        format: bundles::INDEX_FORMAT.into(),
        version: bundles::INDEX_VERSION,
        generated,
        vendors,
        catalog: None,
    };
    let first = index(100, vec![entry("prusa", "1.0.2"), entry("bambu", "1.0.0")]);
    assert!(bundles::check_fresh(&first, None).is_ok());
    let seen = bundles::remember_index(&first, None);
    // Ten sam indeks jeszcze raz – w porządku.
    assert!(bundles::check_fresh(&first, Some(&seen)).is_ok());
    // Starszy indeks.
    assert!(bundles::check_fresh(&index(99, vec![entry("prusa", "1.0.2")]), Some(&seen)).is_err());
    // Nowszy, ale z cofniętą wersją.
    let err = bundles::check_fresh(&index(101, vec![entry("prusa", "1.0.1")]), Some(&seen)).unwrap_err();
    assert!(err.contains("prusa"), "{err}");
    // Nowszy, bez producenta – wersje zapamiętane zostają.
    let later = index(102, vec![entry("prusa", "1.0.3")]);
    assert!(bundles::check_fresh(&later, Some(&seen)).is_ok());
    let seen2 = bundles::remember_index(&later, Some(&seen));
    assert_eq!(seen2.generated, 102);
    assert_eq!(seen2.versions["bambu"], "1.0.0");
    assert_eq!(seen2.versions["prusa"], "1.0.3");
    assert!(bundles::check_fresh(&index(103, vec![entry("bambu", "0.9")]), Some(&seen2)).is_err());
}

#[test]
fn signed_index_is_verified_before_parsing() {
    use config::signing::{SecretKey, parse_public_keys};
    let tmp = Tmp::new("signed");
    let bundled = small_profiles(&tmp);
    let out = tmp.0.join("out");
    build_bundles(&bundled, &out, None, 1_700_000_000).unwrap();
    let key = SecretKey::from_seed(&[7; 32]);
    let sig_path = bundles::sign_index_file(&out, &key).unwrap();
    assert!(sig_path.ends_with("profiles-index.json.sig"));
    let keys = parse_public_keys(&key.public().to_line("test")).unwrap();
    let bytes = std::fs::read(out.join(INDEX_FILE)).unwrap();
    let sig = std::fs::read(&sig_path).unwrap();
    assert_eq!(bundles::verify_index(&bytes, Some(&sig), &keys).unwrap().vendors.len(), 4);
    // Zmieniony indeks (np. inna suma archiwum) – odrzucony.
    let mut evil = bytes.clone();
    let pos = evil.windows(6).position(|w| w == b"sha256").unwrap() + 10;
    evil[pos] = if evil[pos] == b'0' { b'1' } else { b'0' };
    assert!(bundles::verify_index(&evil, Some(&sig), &keys).is_err());
    // Bez kluczy – odrzucony; podpis innym kluczem – odrzucony.
    assert!(bundles::verify_index(&bytes, Some(&sig), &[]).is_err());
    let other = parse_public_keys(&SecretKey::from_seed(&[8; 32]).public().to_line("")).unwrap();
    assert!(bundles::verify_index(&bytes, Some(&sig), &other).is_err());
    // Śmieci w miejscu indeksu, poprawnie podpisane – błąd parsowania, nie panika.
    let junk = b"\xff\xfe not json";
    assert!(bundles::verify_index(junk, Some(key.sign(junk).as_bytes()), &keys).is_err());
    // Bez podpisu (tylko za zgodą użytkownika) – sam odczyt.
    assert!(bundles::verify_index(&bytes, None, &[]).is_ok());
}

#[test]
fn package_diff_shows_changes_and_inherited_effects() {
    use config::bundle_diff::{KeyCategory, diff_bundle};
    let tmp = Tmp::new("diff");
    let bundled = small_profiles(&tmp);
    let cache = tmp.0.join("cache");
    let user = tmp.0.join("user");
    // Preset użytkownika dziedziczący po filamencie generic.
    let mut lib = PresetLibrary::new();
    let _ = load_system(&mut lib, &bundled, None);
    let parent = lib
        .iter()
        .find(|p| {
            p.file.id.starts_with("generic.") && p.file.kind == config::PresetType::Filament && p.file.instantiable
        })
        .map(|p| p.file.id.clone())
        .unwrap();
    std::fs::create_dir_all(user.join("filament")).unwrap();
    std::fs::write(
        user.join("filament/user.filament.mine.json"),
        format!(r#"{{"schema":1,"id":"user.filament.mine","type":"filament","name":"Mine","inherits":"{parent}"}}"#),
    )
    .unwrap();

    // Nowa wersja pakietu generic: zmieniona temperatura rodzica, nowy preset z G-code M500.
    let src = tmp.0.join("src");
    copy_dir(&bundled.join("generic"), &src);
    set_version(&src, "generic", "9.0.0");
    let parent_file = std::fs::read_dir(src.join("filament"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            let j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
            j["id"] == parent.as_str()
        })
        .unwrap();
    let mut j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&parent_file).unwrap()).unwrap();
    j["settings"]["nozzle_temperature"] = serde_json::json!([299]);
    j["settings"]["filament_start_gcode"] = serde_json::json!("M104 S200\nM500 ; store\nM502");
    std::fs::write(&parent_file, j.to_string()).unwrap();
    std::fs::write(
        src.join("filament/generic.filament.extra.json"),
        format!(
            r#"{{"schema":1,"id":"generic.filament.extra","type":"filament","name":"Extra","inherits":"{parent}"}}"#
        ),
    )
    .unwrap();
    let bytes = pack_vendor_dir(&src).unwrap();
    let entry = entry_for("generic", "9.0.0", &bytes);
    let staged = bundles::stage_bundle(&cache, &bundled, &entry, &bytes, Schema::builtin()).unwrap();
    let d = diff_bundle(&staged.dir, "generic", &bundled, &cache, Some(&user));
    staged.discard();
    assert!(!cache.exists() || std::fs::read_dir(&cache).unwrap().next().is_none(), "staging left behind");

    assert_eq!(d.vendor, "generic");
    assert!(d.added.iter().any(|p| p.id == "generic.filament.extra"), "{:?}", d.added);
    let changed = d.changed.iter().find(|p| p.id == parent).unwrap();
    let temp = changed.keys.iter().find(|k| k.key == "nozzle_temperature").unwrap();
    assert_eq!(temp.category, Some(KeyCategory::Temperature));
    assert_eq!(temp.new, Some(serde_json::json!([299])));
    assert!(changed.keys.iter().any(|k| k.key == "filament_start_gcode" && k.category == Some(KeyCategory::Gcode)));
    // Preset użytkownika i presety innych producentów dziedziczące po zmienionym rodzicu.
    let mine = d.affected.iter().find(|p| p.id == "user.filament.mine").unwrap();
    assert!(mine.user);
    assert!(mine.keys.iter().any(|k| k.key == "nozzle_temperature"));
    assert!(d.affected.iter().all(|p| !p.id.starts_with("generic.")));
    let codes: Vec<&str> = d.firmware.iter().map(|h| h.code.as_str()).collect();
    assert!(codes.contains(&"M500") && codes.contains(&"M502"), "{codes:?}");
    assert!(d.removed.is_empty());
}

#[test]
fn read_limited_checks_kind_and_size() {
    let tmp = Tmp::new("limited");
    let f = tmp.0.join("a.bin");
    std::fs::write(&f, [1u8; 10]).unwrap();
    assert_eq!(bundles::read_limited(&f, 10).unwrap().len(), 10);
    assert!(bundles::read_limited(&f, 9).is_err(), "too large");
    assert!(bundles::read_limited(&tmp.0, 1000).is_err(), "directory");
    assert!(bundles::read_limited(&tmp.0.join("missing"), 1000).is_err());
}

#[test]
fn reserved_windows_names() {
    for n in ["con", "NUL", "aux.png", "prn.txt", "com1", "LPT9.x.png", "nul "] {
        assert!(bundles::reserved_windows_name(n), "{n}");
    }
    for n in ["console.png", "com0", "com10", "lpt", "cover.png"] {
        assert!(!bundles::reserved_windows_name(n), "{n}");
    }
}

// ---------- wybór producentów ----------

fn set(ids: &[&str]) -> std::collections::BTreeSet<String> {
    ids.iter().map(|s| s.to_string()).collect()
}

fn write_json(path: &Path, v: serde_json::Value) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_string_pretty(&v).unwrap()).unwrap();
}

fn vendor<'a>(sources: &'a [bundles::VendorSource], id: &str) -> &'a bundles::VendorSource {
    sources.iter().find(|s| s.vendor == id).unwrap()
}

#[test]
fn no_vendor_setting_loads_everything() {
    let tmp = Tmp::new("sel-all");
    let bundled = small_profiles(&tmp);
    let (lib, sources, diags) = bundles::load_library_selected(&bundled, None, None, None, &[]);
    assert!(diags.iter().all(|d| d.severity != config::Severity::Error), "{diags:?}");
    assert_eq!(sources.len(), 4);
    assert!(sources.iter().all(|s| s.enabled && s.loaded && s.needed_by.is_empty()));
    let mut all = PresetLibrary::new();
    load_system(&mut all, &bundled, None);
    assert_eq!(lib.len(), all.len(), "same as loading every package");
}

#[test]
fn only_enabled_vendors_are_loaded() {
    let tmp = Tmp::new("sel-some");
    let bundled = small_profiles(&tmp);
    let (lib, sources, diags) = bundles::load_library_selected(&bundled, None, None, Some(&set(&["prusa"])), &[]);
    assert!(diags.iter().all(|d| d.severity != config::Severity::Error), "{diags:?}");
    // Wszystkie zainstalowane pakiety są na liście, wczytane tylko prusa i generic (zawsze).
    assert_eq!(sources.len(), 4);
    for (id, on) in [("generic", true), ("prusa", true), ("bambu", false), ("creality", false)] {
        let s = vendor(&sources, id);
        assert_eq!((s.enabled, s.loaded), (on, on), "{id}");
    }
    assert!(lib.iter().any(|p| p.file.id.starts_with("prusa.")));
    assert!(lib.get("fdm.printer.common").is_some());
    assert!(!lib.iter().any(|p| p.file.id.starts_with("bambu.") || p.file.id.starts_with("creality.")));
    // Puste ustawienie – tylko generic.
    let (lib, ..) = bundles::load_library_selected(&bundled, None, None, Some(&set(&[])), &[]);
    assert!(lib.iter().all(|p| !p.file.id.starts_with("prusa.")));
    assert!(lib.get("generic.filament.pla").is_some());
}

#[test]
fn user_presets_keep_their_disabled_vendor_loaded() {
    let tmp = Tmp::new("sel-user");
    let bundled = small_profiles(&tmp);
    let user = tmp.0.join("user");
    write_json(
        &user.join("filament/my.json"),
        serde_json::json!({"schema": 1, "id": "user.filament.my", "type": "filament", "name": "My ABS",
            "inherits": "bambu.filament.bambu_abs_base", "settings": {"nozzle_temperature": 250}}),
    );
    // „Moje drukarki”: drukarka wyłączonego producenta.
    let required = vec!["creality.k1.0.4".to_string()];
    let (lib, sources, diags) =
        bundles::load_library_selected(&bundled, None, Some(&user), Some(&set(&["prusa"])), &required);
    assert!(diags.iter().all(|d| d.severity != config::Severity::Error), "{diags:?}");
    let bambu = vendor(&sources, "bambu");
    assert!(!bambu.enabled && bambu.loaded);
    assert_eq!(bambu.needed_by, ["user.filament.my"]);
    let creality = vendor(&sources, "creality");
    assert!(!creality.enabled && creality.loaded);
    assert_eq!(creality.needed_by, ["creality.k1.0.4"]);
    assert!(vendor(&sources, "prusa").needed_by.is_empty());
    // Preset użytkownika działa (pełny łańcuch dziedziczenia).
    let flat = lib.flatten("user.filament.my").unwrap();
    assert!(flat.settings.contains_key("nozzle_temperature"));
    assert!(lib.flatten("creality.k1.0.4").is_ok());
    assert_eq!(
        bundles::package_of(&lib, &sources, "user.filament.my").map(|i| sources[i].vendor.as_str()),
        Some("bambu")
    );
    assert_eq!(
        bundles::package_of(&lib, &sources, "creality.k1.0.4").map(|i| sources[i].vendor.as_str()),
        Some("creality")
    );
    // Bez wyboru producentów (wszyscy) nic nie jest oznaczane jako „potrzebne”.
    let (_, sources, _) = bundles::load_library_selected(&bundled, None, Some(&user), None, &required);
    assert!(sources.iter().all(|s| s.needed_by.is_empty()));
}

#[test]
fn needed_packages_found_by_file_name_and_transitively() {
    let tmp = Tmp::new("sel-chain");
    let bundled = small_profiles(&tmp);
    // Pakiet z identyfikatorami bez przedrostka producenta, dziedziczący z innego pakietu.
    let acme = bundled.join("acme");
    write_json(&acme.join("_vendor.json"), serde_json::json!({"vendor": "acme", "version": "1.0.0"}));
    write_json(
        &acme.join("filament/widget.abs.json"),
        serde_json::json!({"schema": 1, "id": "widget.abs", "type": "filament", "name": "Widget ABS",
            "inherits": "bambu.filament.bambu_abs_base", "origin": "system"}),
    );
    let user = tmp.0.join("user");
    write_json(
        &user.join("filament/w.json"),
        serde_json::json!({"schema": 1, "id": "user.w", "type": "filament", "name": "My Widget", "inherits": "widget.abs"}),
    );
    // Odwołanie do presetu, którego nie ma nigdzie – bez błędu wczytania, bez dodatkowych pakietów.
    write_json(
        &user.join("filament/orphan.json"),
        serde_json::json!({"schema": 1, "id": "user.orphan", "type": "filament", "name": "Orphan", "inherits": "nowhere.x"}),
    );
    let (lib, sources, _) = bundles::load_library_selected(&bundled, None, Some(&user), Some(&set(&["prusa"])), &[]);
    assert_eq!(vendor(&sources, "acme").needed_by, ["user.w"]);
    assert!(vendor(&sources, "bambu").loaded, "parent of acme's preset");
    assert_eq!(vendor(&sources, "bambu").needed_by, ["widget.abs"]);
    assert!(!vendor(&sources, "creality").loaded);
    assert!(lib.flatten("user.w").is_ok());
    assert!(lib.flatten("user.orphan").is_err());
}

#[test]
fn printers_only_library_covers_all_vendors() {
    let tmp = Tmp::new("sel-printers");
    let bundled = small_profiles(&tmp);
    let sources = system_sources(&bundled, None);
    let mut lib = PresetLibrary::new();
    let diags = bundles::load_printers(&mut lib, &bundled, &sources);
    assert!(diags.iter().all(|d| d.severity != config::Severity::Error), "{diags:?}");
    assert!(lib.flatten("creality.k1.0.4").is_ok());
    assert!(lib.iter().any(|p| p.file.id.starts_with("bambu.") && p.file.kind == config::PresetType::PrinterModel));
    assert!(lib.iter().all(|p| !matches!(p.file.kind, config::PresetType::Filament | config::PresetType::Process)));
}

#[test]
fn dangling_ids_do_not_load_packages_by_prefix() {
    let tmp = Tmp::new("sel-dangling");
    let bundled = small_profiles(&tmp);
    let user = tmp.0.join("user");
    // Przedrostek pakietu creality, ale takiego presetu w nim nie ma.
    write_json(
        &user.join("filament/x.json"),
        serde_json::json!({"schema": 1, "id": "user.x", "type": "filament", "name": "X", "inherits": "creality.filament.gone"}),
    );
    let (_, sources, _) = bundles::load_library_selected(&bundled, None, Some(&user), Some(&set(&["prusa"])), &[]);
    let creality = vendor(&sources, "creality");
    assert!(!creality.loaded && creality.needed_by.is_empty());
    assert_eq!(bundles::package_with_preset(&sources, "creality.filament.gone", true), None);
    assert_eq!(
        bundles::package_with_preset(&sources, "creality.k1.0.4", true).map(|i| sources[i].vendor.as_str()),
        Some("creality")
    );
}

#[test]
fn required_presets_are_not_starved_by_broken_references() {
    let tmp = Tmp::new("sel-starve");
    let bundled = small_profiles(&tmp);
    let user = tmp.0.join("user");
    for i in 0..bundles::MAX_LOOKUPS + 10 {
        write_json(
            &user.join(format!("filament/b{i}.json")),
            serde_json::json!({"schema": 1, "id": format!("user.b{i}"), "type": "filament", "name": format!("B{i}"),
                "inherits": format!("aaa.missing{i:04}")}),
        );
    }
    let required = vec!["creality.k1.0.4".to_string()];
    let (lib, sources, _) =
        bundles::load_library_selected(&bundled, None, Some(&user), Some(&set(&["prusa"])), &required);
    assert!(vendor(&sources, "creality").loaded);
    assert!(lib.get("creality.k1.0.4").is_some());
}
