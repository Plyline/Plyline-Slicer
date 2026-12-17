// SPDX-License-Identifier: AGPL-3.0-or-later
//! Biblioteka presetów: wczytywanie, dziedziczenie, kompatybilność, walidacja,
//! tworzenie presetów użytkownika.

use crate::diag::{ConfigError, Diagnostic};
use crate::expr::{self, EvalContext, ExprError};
use crate::preset::{Defined, FlatPreset, Origin, PRESET_SCHEMA, PresetFile, PresetType};
use crate::resolve::{ResolvedConfig, Selection, resolve};
use crate::schema::Schema;
use crate::value::Value;
use indexmap::IndexMap;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Preset {
    pub file: PresetFile,
    pub path: Option<PathBuf>,
}

#[derive(Debug, Default)]
pub struct PresetLibrary {
    presets: IndexMap<String, Preset>,
}

impl PresetLibrary {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, file: PresetFile, path: Option<PathBuf>) -> Result<(), ConfigError> {
        if file.schema != PRESET_SCHEMA {
            return Err(ConfigError::UnsupportedSchema { id: file.id, found: file.schema, supported: PRESET_SCHEMA });
        }
        if self.presets.contains_key(&file.id) {
            return Err(ConfigError::DuplicateId(file.id));
        }
        self.presets.insert(file.id.clone(), Preset { file, path });
        Ok(())
    }

    /// Zastępuje istniejący preset (np. po edycji presetu użytkownika) albo dodaje nowy.
    pub fn upsert(&mut self, file: PresetFile, path: Option<PathBuf>) {
        self.presets.insert(file.id.clone(), Preset { file, path });
    }

    pub fn remove(&mut self, id: &str) -> Option<Preset> {
        self.presets.shift_remove(id)
    }

    /// Wczytuje rekurencyjnie wszystkie `*.json` z katalogu. Pole `origin`
    /// jest ustawiane na `origin` niezależnie od zawartości pliku, żeby preset
    /// użytkownika nie mógł udawać systemowego. Błędy pojedynczych plików
    /// trafiają do diagnostyki, a reszta plików wczytuje się dalej.
    pub fn load_dir(&mut self, dir: &Path, origin: Origin) -> Vec<Diagnostic> {
        let mut diags = Vec::new();
        let mut files = Vec::new();
        collect_json(dir, &mut files, &mut diags);
        files.sort();
        for path in files {
            if let Err(e) = self.load_file(&path, origin) {
                diags.push(Diagnostic::error(None, None, e.to_string()));
            }
        }
        diags
    }

    pub fn load_file(&mut self, path: &Path, origin: Origin) -> Result<(), ConfigError> {
        let src = std::fs::read_to_string(path).map_err(|source| ConfigError::Io { path: path.into(), source })?;
        let mut file = PresetFile::from_json(&src).map_err(|source| ConfigError::Json { path: path.into(), source })?;
        file.origin = origin;
        self.add(file, Some(path.into()))
    }

    pub fn get(&self, id: &str) -> Option<&Preset> {
        self.presets.get(id)
    }

    pub fn len(&self) -> usize {
        self.presets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.presets.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Preset> {
        self.presets.values()
    }

    pub fn of_kind(&self, kind: PresetType) -> impl Iterator<Item = &Preset> {
        self.presets.values().filter(move |p| p.file.kind == kind)
    }

    /// Rozwija łańcuch `inherits`. Ustawienia z presetów bliżej liścia nadpisują
    /// ustawienia rodziców; tagi są sumowane; `compatible` i `printer_model`
    /// biorą wartość najbliższą liściowi.
    pub fn flatten(&self, id: &str) -> Result<FlatPreset, ConfigError> {
        let mut chain: Vec<&PresetFile> = Vec::new();
        let mut seen = HashSet::new();
        let mut cur = id.to_string();
        loop {
            if !seen.insert(cur.clone()) {
                let mut ids: Vec<String> = chain.iter().map(|p| p.id.clone()).collect();
                ids.push(cur);
                return Err(ConfigError::InheritanceCycle(ids));
            }
            let p = &self.presets.get(&cur).ok_or_else(|| ConfigError::NotFound(cur.clone()))?.file;
            if let Some(child) = chain.last()
                && child.kind != p.kind
            {
                return Err(ConfigError::ParentKindMismatch {
                    child: child.id.clone(),
                    child_kind: child.kind.to_string(),
                    parent: p.id.clone(),
                    parent_kind: p.kind.to_string(),
                });
            }
            chain.push(p);
            match &p.inherits {
                Some(parent) => cur = parent.clone(),
                None => break,
            }
        }

        let leaf = chain[0];
        let mut flat = FlatPreset {
            id: leaf.id.clone(),
            name: leaf.name.clone(),
            kind: leaf.kind,
            origin: leaf.origin,
            instantiable: leaf.instantiable,
            chain: chain.iter().map(|p| p.id.clone()).collect(),
            tags: Vec::new(),
            compatible: None,
            printer_model: None,
            settings: IndexMap::new(),
            overrides: IndexMap::new(),
        };
        for p in chain.iter().rev() {
            for (k, v) in &p.settings {
                flat.settings.insert(k.clone(), Defined { raw: v.clone(), defined_in: p.id.clone() });
            }
            for (k, v) in &p.overrides {
                flat.overrides.insert(k.clone(), Defined { raw: v.clone(), defined_in: p.id.clone() });
            }
            for t in &p.tags {
                if !flat.tags.contains(t) {
                    flat.tags.push(t.clone());
                }
            }
            if p.compatible.is_some() {
                flat.compatible = p.compatible.clone();
            }
            if p.printer_model.is_some() {
                flat.printer_model = p.printer_model.clone();
            }
        }
        Ok(flat)
    }

    /// Czy filament/process `preset_id` pasuje do drukarki `printer_id`.
    pub fn is_compatible(&self, schema: &Schema, preset_id: &str, printer_id: &str) -> Result<bool, String> {
        let preset = self.flatten(preset_id).map_err(|e| e.to_string())?;
        let Some(cond) = preset.compatible else {
            return Ok(true);
        };
        let printer = self.flatten(printer_id).map_err(|e| e.to_string())?;
        let cfg = resolve(self, schema, &Selection::printer_only(printer_id)).map_err(|e| e.to_string())?;
        eval_compat(&cond, &cfg, &printer.tags)
            .map_err(|e| i18n::tr!("Compatibility condition `{id}`: {err}", id = preset_id, err = e))
    }

    /// Wybieralne presety danego typu, pasujące do drukarki, posortowane po nazwie.
    /// Presety z błędnym warunkiem są pomijane (walidacja je zgłasza).
    pub fn compatible_presets(&self, schema: &Schema, kind: PresetType, printer_id: &str) -> Vec<&Preset> {
        let Some(mut check) = self.compat_checker(schema, printer_id) else {
            return Vec::new();
        };
        let mut out: Vec<&Preset> =
            self.of_kind(kind).filter(|p| p.file.instantiable).filter(|p| check.matches(&p.file.id)).collect();
        out.sort_by(|a, b| a.file.name.cmp(&b.file.name));
        out
    }

    /// Sprawdzanie zgodności wielu presetów z jedną drukarką: konfiguracja drukarki liczona
    /// raz, a wynik każdego warunku `compatible` zapamiętany (presety producentów dzielą warunki).
    /// `None`, gdy drukarki nie da się rozwinąć ani rozwiązać.
    pub fn compat_checker(&self, schema: &Schema, printer_id: &str) -> Option<CompatChecker<'_>> {
        let printer = self.flatten(printer_id).ok()?;
        let cfg = resolve(self, schema, &Selection::printer_only(printer_id)).ok()?;
        Some(CompatChecker { lib: self, cfg, tags: printer.tags, memo: HashMap::new() })
    }

    /// Warunek `compatible` najbliższy liściowi łańcucha `inherits` – bez rozwijania ustawień.
    /// Błąd przy brakującym rodzicu, cyklu albo rodzicu innego typu (jak [`Self::flatten`]).
    fn compat_condition(&self, id: &str) -> Result<Option<&str>, ()> {
        let mut seen = HashSet::new();
        let mut cur = self.presets.get(id).ok_or(())?;
        let mut found: Option<&str> = None;
        loop {
            if !seen.insert(cur.file.id.as_str()) {
                return Err(());
            }
            if found.is_none() {
                found = cur.file.compatible.as_deref();
            }
            let Some(parent) = &cur.file.inherits else { return Ok(found) };
            let next = self.presets.get(parent).ok_or(())?;
            if next.file.kind != cur.file.kind {
                return Err(());
            }
            cur = next;
        }
    }

    /// Tworzy preset użytkownika dziedziczący po `parent_id`, zapisując tylko
    /// wartości różne od rodzica (lub od domyślnych ze schematu).
    pub fn derive_user_preset(
        &self,
        schema: &Schema,
        parent_id: &str,
        new_id: &str,
        name: &str,
        values: &IndexMap<String, serde_json::Value>,
    ) -> Result<PresetFile, String> {
        let parent = self.flatten(parent_id).map_err(|e| e.to_string())?;
        let mut file = PresetFile::new(new_id, parent.kind, name);
        file.inherits = Some(parent_id.to_string());
        for (key, raw) in values {
            let def = schema.get(key).ok_or_else(|| i18n::tr!("Unknown key `{key}`", key = key))?;
            let new = schema.coerce(def, raw).map_err(|e| i18n::tr!("`{key}`: {err}", key = key, err = e))?;
            let inherited = parent.settings.get(key).map(|d| &d.raw).unwrap_or(&def.default);
            if schema.coerce(def, inherited).ok().as_ref() != Some(&new) {
                file.settings.insert(key.clone(), new.to_json());
            }
        }
        Ok(file)
    }

    /// „Odłącza” preset od rodziców: pełna kopia bez `inherits`.
    pub fn detach(&self, id: &str, new_id: &str, name: &str) -> Result<PresetFile, ConfigError> {
        let flat = self.flatten(id)?;
        let mut file = PresetFile::new(new_id, flat.kind, name);
        file.tags = flat.tags;
        file.compatible = flat.compatible;
        file.printer_model = flat.printer_model;
        file.settings = flat.settings.into_iter().map(|(k, d)| (k, d.raw)).collect();
        file.overrides = flat.overrides.into_iter().map(|(k, d)| (k, d.raw)).collect();
        Ok(file)
    }

    /// Pełna walidacja biblioteki (do CI repo presetów i komendy `validate`).
    pub fn validate(&self, schema: &Schema) -> Vec<Diagnostic> {
        let mut out = Vec::new();
        // Każda wybieralna drukarka rozwiązana raz (sprawdzenie drukarki i zgodności
        // filamentów/procesów – przy dużej bibliotece to większość czasu).
        let printers: Vec<(&str, Result<ResolvedConfig, String>, Vec<String>)> = self
            .of_kind(PresetType::Printer)
            .filter(|p| p.file.instantiable)
            .map(|p| {
                let id = p.file.id.as_str();
                let cfg = resolve(self, schema, &Selection::printer_only(id)).map_err(|e| e.to_string());
                let tags = self.flatten(id).map(|f| f.tags).unwrap_or_default();
                (id, cfg, tags)
            })
            .collect();
        for p in self.presets.values() {
            self.validate_preset(schema, &p.file, &printers, &mut out);
        }
        out
    }

    fn validate_preset(
        &self,
        schema: &Schema,
        f: &PresetFile,
        printers: &[(&str, Result<ResolvedConfig, String>, Vec<String>)],
        out: &mut Vec<Diagnostic>,
    ) {
        let id = Some(f.id.as_str());
        let flat = match self.flatten(&f.id) {
            Ok(flat) => flat,
            Err(e) => {
                out.push(Diagnostic::error(id, None, e.to_string()));
                return;
            }
        };

        if f.kind == PresetType::PrinterModel {
            if !f.settings.is_empty() || !f.overrides.is_empty() {
                out.push(Diagnostic::error(
                    id,
                    None,
                    i18n::tr!("A printer model cannot have `settings` or `overrides`"),
                ));
            }
            return;
        }

        for (key, raw) in &f.settings {
            let Some(def) = schema.get(key) else {
                out.push(Diagnostic::warning(id, Some(key), i18n::tr!("Unknown key (skipped)")));
                continue;
            };
            if def.owner != f.kind {
                out.push(Diagnostic::error(
                    id,
                    Some(key),
                    i18n::tr!("Key belongs to a preset of type {kind}", kind = def.owner),
                ));
                continue;
            }
            match schema.coerce(def, raw) {
                Err(e) => out.push(Diagnostic::error(id, Some(key), e)),
                Ok(crate::schema::SettingValue::Literal(v)) => {
                    if let Some(w) = schema.range_warning(def, &v) {
                        out.push(Diagnostic::warning(id, Some(key), i18n::tr!("out of range: {detail}", detail = w)));
                    }
                }
                Ok(_) => {}
            }
        }

        if !f.overrides.is_empty() && f.kind != PresetType::Filament {
            out.push(Diagnostic::error(id, None, i18n::tr!("`overrides` are allowed only in filaments")));
        }
        for (key, raw) in &f.overrides {
            match schema.get(key) {
                None => out.push(Diagnostic::warning(id, Some(key), i18n::tr!("Unknown key in overrides"))),
                Some(def) if !def.filament_overridable => {
                    out.push(Diagnostic::error(id, Some(key), i18n::tr!("A filament cannot override this key")))
                }
                Some(def) => {
                    if let Err(e) = schema.coerce(def, raw) {
                        out.push(Diagnostic::error(id, Some(key), e));
                    }
                }
            }
        }

        if let Some(cond) = &f.compatible {
            if !matches!(f.kind, PresetType::Filament | PresetType::Process) {
                out.push(Diagnostic::error(
                    id,
                    None,
                    i18n::tr!("`compatible` only makes sense for filaments and processes"),
                ));
            }
            match expr::parse(cond) {
                Err(e) => out.push(Diagnostic::error(id, None, i18n::tr!("Compatibility condition: {err}", err = e))),
                Ok(e) => {
                    let mut vars = Vec::new();
                    e.variables(&mut vars);
                    for v in vars {
                        match schema.get(&v) {
                            Some(def) if def.owner == PresetType::Printer => {}
                            Some(_) => out.push(Diagnostic::warning(
                                id,
                                None,
                                i18n::tr!("The condition uses `{name}`, which is not a printer setting", name = v),
                            )),
                            None => out.push(Diagnostic::error(
                                id,
                                None,
                                i18n::tr!("The condition uses unknown `{name}`", name = v),
                            )),
                        }
                    }
                }
            }
        }

        match f.kind {
            PresetType::Printer => {
                if let Some(model) = &flat.printer_model {
                    match self.presets.get(model) {
                        Some(m) if m.file.kind == PresetType::PrinterModel => {}
                        _ => out.push(Diagnostic::warning(
                            id,
                            None,
                            i18n::tr!("Printer model `{model}` not found", model = model),
                        )),
                    }
                }
                if f.instantiable {
                    match printers.iter().find(|(p, _, _)| *p == f.id).map(|(_, cfg, _)| cfg) {
                        Some(Ok(cfg)) => {
                            out.extend(cfg.diagnostics.iter().filter(|d| d.preset.as_deref() == id).cloned())
                        }
                        Some(Err(e)) => out.push(Diagnostic::error(id, None, e.clone())),
                        None => {}
                    }
                }
            }
            PresetType::Filament | PresetType::Process if f.instantiable => {
                let any = match flat.compatible.as_deref() {
                    None => !printers.is_empty(),
                    Some(cond) => printers.iter().any(|(_, cfg, tags)| {
                        cfg.as_ref().is_ok_and(|cfg| eval_compat(cond, cfg, tags).unwrap_or(false))
                    }),
                };
                if !any {
                    out.push(Diagnostic::warning(id, None, i18n::tr!("Does not match any printer in the library")));
                }
            }
            _ => {}
        }
    }
}

/// Zgodność presetów z jedną drukarką (zob. [`PresetLibrary::compat_checker`]).
pub struct CompatChecker<'a> {
    lib: &'a PresetLibrary,
    cfg: ResolvedConfig,
    tags: Vec<String>,
    /// Warunek → wynik (błędny warunek – `false`).
    memo: HashMap<String, bool>,
}

impl CompatChecker<'_> {
    /// Czy preset pasuje do drukarki: brak warunku – tak; błąd łańcucha albo warunku – nie.
    pub fn matches(&mut self, preset_id: &str) -> bool {
        match self.lib.compat_condition(preset_id) {
            Ok(None) => true,
            Ok(Some(cond)) => {
                if let Some(&ok) = self.memo.get(cond) {
                    return ok;
                }
                let ok = eval_compat(cond, &self.cfg, &self.tags).unwrap_or(false);
                self.memo.insert(cond.to_string(), ok);
                ok
            }
            Err(()) => false,
        }
    }
}

fn eval_compat(cond: &str, cfg: &ResolvedConfig, tags: &[String]) -> Result<bool, ExprError> {
    struct Ctx<'a> {
        cfg: &'a ResolvedConfig,
        tags: &'a [String],
    }
    impl EvalContext for Ctx<'_> {
        fn var(&self, name: &str) -> Result<Value, ExprError> {
            self.cfg.get(name).ok_or_else(|| ExprError::UnknownVariable(name.to_string()))
        }
        fn has_tag(&self, tag: &str) -> bool {
            self.tags.iter().any(|t| t == tag)
        }
    }
    let v = expr::parse(cond)?.eval(&Ctx { cfg, tags })?;
    v.as_bool()
        .ok_or_else(|| ExprError::Type(i18n::tr!("The condition returned {ty} instead of bool", ty = v.type_name())))
}

fn collect_json(dir: &Path, out: &mut Vec<PathBuf>, diags: &mut Vec<Diagnostic>) {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) => {
            diags.push(Diagnostic::error(
                None,
                None,
                i18n::tr!("Cannot read {path}: {err}", path = dir.display(), err = e),
            ));
            return;
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_json(&path, out, diags);
        } else if path.extension().is_some_and(|e| e == "json")
            && path.file_name().is_none_or(|n| n != crate::bundles::VENDOR_META)
        {
            out.push(path);
        }
    }
}

/// Największy plik presetu czytany przy sprawdzaniu, do którego presetu należy plik.
const MAX_PRESET_FILE: u64 = 2 * 1024 * 1024;

/// Bezpieczna nazwa pliku (bez rozszerzenia) dla identyfikatora presetu.
pub fn preset_file_stem(id: &str) -> String {
    id.chars().map(|c| if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' }).collect()
}

/// Czy `path` to zwykły plik (nie dowiązanie) z presetem o identyfikatorze `id`.
fn holds_preset(path: &Path, id: &str) -> bool {
    use std::io::Read;
    let Ok(meta) = std::fs::symlink_metadata(path) else { return false };
    if !meta.is_file() || meta.len() > MAX_PRESET_FILE {
        return false;
    }
    let mut text = String::new();
    let read = std::fs::File::open(path).and_then(|f| f.take(MAX_PRESET_FILE).read_to_string(&mut text));
    read.is_ok() && PresetFile::from_json(text.trim_start_matches('\u{feff}')).is_ok_and(|p| p.id == id)
}

/// Zapisuje preset jako `<dir>/<typ>/<id>.json` i zwraca ścieżkę. Gdy ta nazwa jest zajęta
/// przez inny preset (różne identyfikatory dające tę samą bezpieczną nazwę, także przy
/// systemie plików bez rozróżniania wielkości liter), dowiązanie albo katalog – wybiera
/// `<id>-2.json`, `<id>-3.json`… Dowiązań symbolicznych nie nadpisuje.
pub fn write_preset(dir: &Path, file: &PresetFile) -> std::io::Result<PathBuf> {
    let safe = preset_file_stem(&file.id);
    let sub = dir.join(file.kind.to_string());
    std::fs::create_dir_all(&sub)?;
    for n in 1..=1000u32 {
        let name = if n == 1 { format!("{safe}.json") } else { format!("{safe}-{n}.json") };
        let path = sub.join(name);
        let free = match std::fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
            Err(e) => return Err(e),
            Ok(_) => holds_preset(&path, &file.id),
        };
        if free {
            std::fs::write(&path, file.to_json_pretty() + "\n")?;
            return Ok(path);
        }
    }
    Err(std::io::Error::other(format!("{}: no free file name for {}", sub.display(), file.id)))
}
