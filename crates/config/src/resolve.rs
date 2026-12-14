// SPDX-License-Identifier: AGPL-3.0-or-later
//! Rozwiązywanie konfiguracji: stos nadpisań + formuły.
//!
//! Kolejność od najwyższego priorytetu:
//! 1. warstwy użytkownika (ostatnia wygrywa) – np. zmiany niezapisane, ustawienia obiektu,
//! 2. process,
//! 3. `overrides` filamentu (tylko klucze `filament_overridable`),
//! 4. filament (per ekstruder),
//! 5. drukarka,
//! 6. wartości domyślne ze schematu.
//!
//! Każda wartość pamięta, skąd pochodzi (warstwa + preset z łańcucha `inherits`).

use crate::diag::{ConfigError, Diagnostic};
use crate::expr::{self, EvalContext, ExprError};
use crate::library::PresetLibrary;
use crate::preset::{Defined, FlatPreset, PresetType};
use crate::schema::{Kind, Schema, SettingDef, SettingValue, conform};
use crate::value::Value;
use indexmap::IndexMap;
use serde::Serialize;
use std::cell::RefCell;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "index", rename_all = "snake_case")]
pub enum Layer {
    Default,
    Printer,
    Filament(usize),
    FilamentOverride(usize),
    Process,
    User(usize),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Source {
    pub layer: Layer,
    /// Preset z łańcucha dziedziczenia, który faktycznie zdefiniował wartość.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Resolved {
    pub value: Value,
    pub source: Source,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formula: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "scope", content = "values", rename_all = "snake_case")]
pub enum Entry {
    Global(Resolved),
    PerExtruder(Vec<Resolved>),
}

/// Warstwa nadpisań nad presetami (zmiany w edytorze, ustawienia obiektu…).
#[derive(Debug, Clone, Default)]
pub struct UserLayer {
    pub label: String,
    pub values: IndexMap<String, serde_json::Value>,
    /// Tylko dla tego ekstrudera (filamentu); `None` – dla wszystkich.
    pub extruder: Option<usize>,
}

#[derive(Debug, Clone, Default)]
pub struct Selection {
    pub printer: String,
    /// Filament dla kolejnych ekstruderów.
    pub filaments: Vec<String>,
    pub process: Option<String>,
    pub user_layers: Vec<UserLayer>,
}

impl Selection {
    pub fn new(printer: &str, filaments: &[&str], process: Option<&str>) -> Self {
        Selection {
            printer: printer.to_string(),
            filaments: filaments.iter().map(|s| s.to_string()).collect(),
            process: process.map(str::to_string),
            user_layers: Vec::new(),
        }
    }

    pub fn printer_only(printer: &str) -> Self {
        Self::new(printer, &[], None)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ResolvedConfig {
    pub extruders: usize,
    pub entries: IndexMap<String, Entry>,
    pub diagnostics: Vec<Diagnostic>,
}

impl ResolvedConfig {
    /// Wartość klucza; dla kluczy per ekstruder lista wartości.
    pub fn get(&self, key: &str) -> Option<Value> {
        Some(match self.entries.get(key)? {
            Entry::Global(r) => r.value.clone(),
            Entry::PerExtruder(rs) => Value::List(rs.iter().map(|r| r.value.clone()).collect()),
        })
    }

    /// Wartość dla konkretnego ekstrudera (dla kluczy globalnych – wartość globalna).
    pub fn get_for(&self, key: &str, extruder: usize) -> Option<&Resolved> {
        match self.entries.get(key)? {
            Entry::Global(r) => Some(r),
            Entry::PerExtruder(rs) => rs.get(extruder),
        }
    }

    pub fn f64(&self, key: &str) -> Option<f64> {
        self.get_for(key, 0)?.value.as_f64()
    }

    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(|d| d.severity == crate::diag::Severity::Error)
    }
}

struct Slot {
    raw: SettingValue,
    source: Source,
}

fn expect_kind(flat: &FlatPreset, kind: PresetType) -> Result<(), ConfigError> {
    if flat.kind != kind {
        return Err(ConfigError::WrongKind {
            id: flat.id.clone(),
            expected: kind.to_string(),
            found: flat.kind.to_string(),
        });
    }
    Ok(())
}

pub fn resolve(lib: &PresetLibrary, schema: &Schema, sel: &Selection) -> Result<ResolvedConfig, ConfigError> {
    let printer = lib.flatten(&sel.printer)?;
    expect_kind(&printer, PresetType::Printer)?;
    let filaments = sel
        .filaments
        .iter()
        .map(|id| {
            let f = lib.flatten(id)?;
            expect_kind(&f, PresetType::Filament)?;
            Ok(f)
        })
        .collect::<Result<Vec<_>, ConfigError>>()?;
    let process = match &sel.process {
        Some(id) => {
            let p = lib.flatten(id)?;
            expect_kind(&p, PresetType::Process)?;
            Some(p)
        }
        None => None,
    };

    let mut diags = Vec::new();

    let extruders = schema
        .get("extruder_count")
        .and_then(|def| {
            let raw = printer.settings.get("extruder_count").map(|d| &d.raw).unwrap_or(&def.default);
            match schema.coerce(def, raw) {
                Ok(SettingValue::Literal(Value::Int(n))) if n >= 1 => Some(n as usize),
                _ => None,
            }
        })
        .unwrap_or(1);
    // Jedna dysza z podajnikiem wielu filamentów (AMS, MMU, CFS): liczba „ekstruderów”
    // to liczba wybranych filamentów, jak w OrcaSlicerze.
    let single_nozzle = schema
        .get("single_extruder_multi_material")
        .and_then(|def| {
            let raw = printer.settings.get(&def.key).map(|d| &d.raw).unwrap_or(&def.default);
            match schema.coerce(def, raw) {
                Ok(SettingValue::Literal(Value::Bool(b))) => Some(b),
                _ => None,
            }
        })
        .unwrap_or(false);
    let extruders = if single_nozzle { extruders.max(filaments.len()) } else { extruders };
    if filaments.len() > extruders {
        return Err(ConfigError::TooManyFilaments { filaments: filaments.len(), extruders });
    }

    // 1. Wybór surowej wartości z najwyższej warstwy, która ją definiuje.
    let mut slots: IndexMap<String, Vec<Slot>> = IndexMap::new();
    for def in schema.iter() {
        let n = if def.per_extruder { extruders } else { 1 };
        let mut per = Vec::with_capacity(n);
        for i in 0..n {
            per.push(pick(schema, def, i, &printer, &filaments, process.as_ref(), &sel.user_layers, &mut diags));
        }
        slots.insert(def.key.clone(), per);
    }

    // 2. Ewaluacja formuł z wykrywaniem cykli.
    let ev = Evaluator { schema, slots: &slots, cache: RefCell::new(HashMap::new()), stack: RefCell::new(Vec::new()) };
    let mut entries = IndexMap::new();
    for def in schema.iter() {
        let per = &slots[&def.key];
        let mut out = Vec::with_capacity(per.len());
        for (i, slot) in per.iter().enumerate() {
            let value = match ev.value(&def.key, i) {
                Ok(v) => v,
                Err(e) => {
                    diags.push(Diagnostic::error(
                        slot.source.preset.as_deref(),
                        Some(&def.key),
                        i18n::tr!("formula: {err}", err = e),
                    ));
                    fallback(schema, def)
                }
            };
            if let Some(w) = schema.range_warning(def, &value) {
                diags.push(Diagnostic::warning(
                    slot.source.preset.as_deref(),
                    Some(&def.key),
                    i18n::tr!("out of range: {detail}", detail = w),
                ));
            }
            let formula = match &slot.raw {
                SettingValue::Formula(f) => Some(f.clone()),
                SettingValue::Literal(_) => None,
            };
            out.push(Resolved { value, source: slot.source.clone(), formula });
        }
        let entry = if def.per_extruder { Entry::PerExtruder(out) } else { Entry::Global(out.remove(0)) };
        entries.insert(def.key.clone(), entry);
    }

    diags.dedup();
    Ok(ResolvedConfig { extruders, entries, diagnostics: diags })
}

#[allow(clippy::too_many_arguments)]
fn pick(
    schema: &Schema,
    def: &SettingDef,
    extruder: usize,
    printer: &FlatPreset,
    filaments: &[FlatPreset],
    process: Option<&FlatPreset>,
    user_layers: &[UserLayer],
    diags: &mut Vec<Diagnostic>,
) -> Slot {
    let key = def.key.as_str();
    // Kandydaci od najwyższego priorytetu: (warstwa, preset definiujący, surowy JSON).
    let mut candidates: Vec<(Layer, Option<&str>, &serde_json::Value)> = Vec::new();
    for (idx, layer) in user_layers.iter().enumerate().rev() {
        if layer.extruder.is_some_and(|e| e != extruder) {
            continue;
        }
        if let Some(raw) = layer.values.get(key) {
            candidates.push((Layer::User(idx), None, raw));
        }
    }
    fn from(d: &Defined) -> (&str, &serde_json::Value) {
        (d.defined_in.as_str(), &d.raw)
    }
    // Filament dla tego ekstrudera; dla kluczy globalnych – filament pierwszego ekstrudera.
    let filament = filaments.get(extruder);
    match def.owner {
        PresetType::Process => {
            if let Some((id, raw)) = process.and_then(|p| p.settings.get(key)).map(from) {
                candidates.push((Layer::Process, Some(id), raw));
            }
        }
        PresetType::Filament => {
            if let Some((id, raw)) = filament.and_then(|f| f.settings.get(key)).map(from) {
                candidates.push((Layer::Filament(extruder), Some(id), raw));
            }
        }
        PresetType::Printer | PresetType::PrinterModel => {}
    }
    if def.filament_overridable
        && let Some((id, raw)) = filament.and_then(|f| f.overrides.get(key)).map(from)
    {
        candidates.push((Layer::FilamentOverride(extruder), Some(id), raw));
    }
    if def.owner == PresetType::Printer
        && let Some((id, raw)) = printer.settings.get(key).map(from)
    {
        candidates.push((Layer::Printer, Some(id), raw));
    }

    for (layer, preset, raw) in candidates {
        match schema.coerce(def, raw) {
            Ok(v) => {
                let raw = match v {
                    SettingValue::Literal(lit) => SettingValue::Literal(lit.extruder(extruder)),
                    f => f,
                };
                return Slot { raw, source: Source { layer, preset: preset.map(str::to_string) } };
            }
            Err(e) => diags.push(Diagnostic::error(
                preset,
                Some(key),
                i18n::tr!("{err} (value from a lower layer used)", err = e),
            )),
        }
    }
    let raw = schema.coerce(def, &def.default).expect("domyślne sprawdzone przy wczytaniu schematu");
    let raw = match raw {
        SettingValue::Literal(lit) => SettingValue::Literal(lit.extruder(extruder)),
        f => f,
    };
    Slot { raw, source: Source { layer: Layer::Default, preset: None } }
}

fn fallback(schema: &Schema, def: &SettingDef) -> Value {
    if let Ok(SettingValue::Literal(v)) = schema.coerce(def, &def.default) {
        return v.extruder(0);
    }
    match def.kind {
        Kind::Bool => Value::Bool(false),
        Kind::Int => Value::Int(0),
        Kind::Float => Value::Float(0.0),
        Kind::String | Kind::Gcode | Kind::Enum => Value::Str(String::new()),
    }
}

struct Evaluator<'a> {
    schema: &'a Schema,
    slots: &'a IndexMap<String, Vec<Slot>>,
    cache: RefCell<HashMap<(String, usize), Result<Value, ExprError>>>,
    stack: RefCell<Vec<(String, usize)>>,
}

impl Evaluator<'_> {
    fn value(&self, key: &str, i: usize) -> Result<Value, ExprError> {
        let id = (key.to_string(), i);
        if let Some(r) = self.cache.borrow().get(&id) {
            return r.clone();
        }
        if self.stack.borrow().contains(&id) {
            let mut path: Vec<String> = self.stack.borrow().iter().map(|(k, _)| k.clone()).collect();
            path.push(key.to_string());
            let start = path.iter().position(|k| k == key).unwrap_or(0);
            return Err(ExprError::Cycle(path[start..].join(" → ")));
        }
        let slot = &self.slots.get(key).ok_or_else(|| ExprError::UnknownVariable(key.to_string()))?[i];
        let result = match &slot.raw {
            SettingValue::Literal(v) => Ok(v.clone()),
            SettingValue::Formula(f) => {
                self.stack.borrow_mut().push(id.clone());
                let def = self.schema.get(key).expect("slot istnieje tylko dla kluczy ze schematu");
                let ctx = FormulaCtx { ev: self, extruder: def.per_extruder.then_some(i) };
                let r =
                    expr::parse(f).and_then(|e| e.eval(&ctx)).and_then(|v| conform(def, v).map_err(ExprError::Type));
                self.stack.borrow_mut().pop();
                r
            }
        };
        self.cache.borrow_mut().insert(id, result.clone());
        result
    }
}

struct FormulaCtx<'a, 'b> {
    ev: &'a Evaluator<'b>,
    /// `Some(i)` gdy formuła należy do klucza per ekstruder (zmienne per ekstruder
    /// dają wtedy wartość tego samego ekstrudera, a nie listę).
    extruder: Option<usize>,
}

impl EvalContext for FormulaCtx<'_, '_> {
    fn var(&self, name: &str) -> Result<Value, ExprError> {
        let def = self.ev.schema.get(name).ok_or_else(|| ExprError::UnknownVariable(name.to_string()))?;
        if !def.per_extruder {
            return self.ev.value(name, 0);
        }
        match self.extruder {
            Some(i) => self.ev.value(name, i),
            None => {
                let n = self.ev.slots[name].len();
                (0..n).map(|i| self.ev.value(name, i)).collect::<Result<Vec<_>, _>>().map(Value::List)
            }
        }
    }
}
