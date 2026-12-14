// SPDX-License-Identifier: AGPL-3.0-or-later
//! Szablony G-code: `{wyrażenie}` jest zastępowane wartością, np.
//! `M190 S{bed_temperature_initial_layer[0]}` albo `{layer_z + 0.2}`.
//! Wyrażenia używają tego samego języka co formuły i warunki kompatybilności.

use config::expr::{self, EvalContext, ExprError};
use config::{ResolvedConfig, Value};
use std::collections::HashMap;

/// Nazwy znane z PrusaSlicer/OrcaSlicer, żeby wklejony G-code startowy działał.
const ALIASES: &[(&str, &str)] = &[
    ("temperature", "nozzle_temperature"),
    ("first_layer_temperature", "nozzle_temperature_initial_layer"),
    ("first_layer_bed_temperature", "bed_temperature_initial_layer"),
    ("bed_temperature_initial_layer_single", "bed_temperature_initial_layer"),
    ("nozzle_temperature_initial_layer_single", "nozzle_temperature_initial_layer"),
    ("first_layer_height", "initial_layer_height"),
    ("spiral_vase", "spiral_mode"),
    ("perimeters", "wall_loops"),
    ("fill_density", "sparse_infill_density"),
    ("perimeter_speed", "inner_wall_speed"),
    ("external_perimeter_speed", "outer_wall_speed"),
    ("extrusion_width", "line_width"),
    ("external_perimeter_extrusion_width", "outer_wall_line_width"),
    ("retract_length", "retraction_length"),
    ("retract_lift", "z_hop"),
    ("extrusion_multiplier", "filament_flow_ratio"),
    ("min_fan_speed", "fan_min_speed"),
    ("max_fan_speed", "fan_max_speed"),
];

pub struct TemplateContext<'a> {
    pub cfg: &'a ResolvedConfig,
    pub extra: HashMap<String, Value>,
}

impl EvalContext for TemplateContext<'_> {
    fn var(&self, name: &str) -> Result<Value, ExprError> {
        if let Some(v) = self.extra.get(name) {
            return Ok(v.clone());
        }
        let key = ALIASES.iter().find(|(a, _)| *a == name).map(|(_, k)| *k).unwrap_or(name);
        if let Some(v) = self.cfg.get(key) {
            return Ok(v);
        }
        // Numer narzędzia z G-code Orca/PrusaSlicer – na razie zawsze pierwszy ekstruder.
        if matches!(
            name,
            "initial_extruder"
                | "initial_tool"
                | "initial_no_support_extruder"
                | "current_extruder"
                | "filament_extruder_id"
                | "next_extruder"
                | "previous_extruder"
        ) {
            return Ok(Value::Int(0));
        }
        // Ustawienia PrusaSlicera bez odpowiednika – wartości domyślne.
        match name {
            "z_offset" => return Ok(Value::Float(0.0)),
            "filament_abrasive" | "nozzle_high_flow" => return Ok(Value::List(vec![Value::Bool(false)])),
            "filament_notes" => return Ok(Value::List(vec![Value::Str(String::new())])),
            "has_wipe_tower" | "single_extruder_multi_material" | "has_single_extruder_multi_material_priming" => {
                return Ok(Value::Bool(false));
            }
            _ => {}
        }
        Err(ExprError::UnknownVariable(name.to_string()))
    }
}

pub fn format_value(v: &Value) -> String {
    match v {
        Value::Float(f) => crate::num(*f, 4),
        Value::List(items) => items.iter().map(format_value).collect::<Vec<_>>().join(","),
        other => other.to_string(),
    }
}

/// Zwraca wynik i listę błędów. Fragment z błędem zostaje w tekście bez zmian.
/// Bloki warunkowe jak w PrusaSlicer/OrcaSlicer: `{if warunek}…{elsif warunek}…{else}…{endif}`
/// (warunek z błędem liczy się jako fałsz).
pub fn render(template: &str, ctx: &TemplateContext) -> (String, Vec<String>) {
    /// Poziom zagnieżdżenia: czy bieżąca gałąź jest drukowana i czy któraś już była.
    struct Frame {
        parent: bool,
        taken: bool,
        active: bool,
    }
    let mut out = String::with_capacity(template.len());
    let mut errors = Vec::new();
    let mut stack: Vec<Frame> = Vec::new();
    let active = |s: &[Frame]| s.last().is_none_or(|f| f.active);
    let cond = |src: &str, errors: &mut Vec<String>| -> bool {
        match expr::parse(src).and_then(|e| e.eval(ctx)) {
            Ok(v) => truthy(&v),
            Err(e) => {
                errors.push(format!("`{{if {src}}}`: {e}"));
                false
            }
        }
    };
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        if active(&stack) {
            out.push_str(&rest[..start]);
        }
        let after = &rest[start + 1..];
        let Some(end) = closing_brace(after) else {
            if active(&stack) {
                out.push_str(&rest[start..]);
            }
            rest = "";
            break;
        };
        let src = after[..end].trim();
        let word = |w: &str| src.strip_prefix(w).filter(|r| r.is_empty() || r.starts_with(char::is_whitespace));
        if let Some(c) = word("if") {
            let parent = active(&stack);
            let ok = parent && cond(c, &mut errors);
            stack.push(Frame { parent, taken: ok, active: ok });
        } else if let Some(c) = word("elsif") {
            match stack.last() {
                Some(f) => {
                    let (parent, taken) = (f.parent, f.taken);
                    let ok = parent && !taken && cond(c, &mut errors);
                    let f = stack.last_mut().unwrap();
                    f.active = ok;
                    f.taken |= ok;
                }
                None => errors.push(i18n::tr!("{tag} without {opening}", tag = "`{elsif}`", opening = "`{if}`")),
            }
        } else if word("else").is_some_and(str::is_empty) {
            match stack.last_mut() {
                Some(f) => {
                    f.active = f.parent && !f.taken;
                    f.taken = true;
                }
                None => errors.push(i18n::tr!("{tag} without {opening}", tag = "`{else}`", opening = "`{if}`")),
            }
        } else if word("endif").is_some_and(str::is_empty) {
            if stack.pop().is_none() {
                errors.push(i18n::tr!("{tag} without {opening}", tag = "`{endif}`", opening = "`{if}`"));
            }
        } else if active(&stack) {
            match expr::parse(src).and_then(|e| e.eval(ctx)) {
                Ok(v) => out.push_str(&format_value(&v)),
                Err(e) => {
                    errors.push(format!("`{{{src}}}`: {e}"));
                    out.push_str(&rest[start..start + end + 2]);
                }
            }
        }
        rest = &after[end + 1..];
    }
    if active(&stack) {
        out.push_str(rest);
    }
    if !stack.is_empty() {
        errors.push(i18n::tr!("missing {tag}", tag = "`{endif}`"));
    }
    (out, errors)
}

/// Pozycja `}` zamykającej blok (z zagnieżdżonymi `{…}`, np. `{if x{0}==1}`).
fn closing_brace(s: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '{') => depth += 1,
            (None, '}') if depth == 0 => return Some(i),
            (None, '}') => depth -= 1,
            (None, '\n') => return None,
            _ => {}
        }
    }
    None
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Int(i) => *i != 0,
        Value::Float(f) => *f != 0.0,
        Value::Str(s) => !s.is_empty(),
        Value::List(l) => l.first().is_some_and(truthy),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(t: &str, layer: i64) -> (String, Vec<String>) {
        let cfg = ResolvedConfig { extruders: 1, entries: Default::default(), diagnostics: Vec::new() };
        let mut extra = HashMap::new();
        extra.insert("layer_num".to_string(), Value::Int(layer));
        render(t, &TemplateContext { cfg: &cfg, extra })
    }

    #[test]
    fn prusaslicer_templates() {
        let t = "{if layer_num{0}==1}A{else}B{endif} {(layer_num == 1 ? 4 : 2)} {if 'PETG'=~/.*PET.*/}P{endif} {z_offset+1}";
        assert_eq!(run(t, 1), ("A 4 P 1".to_string(), vec![]));
        // Pojedyncza klamra w komentarzu zostaje bez zmian.
        assert_eq!(run("; {\nG1", 1).0, "; {\nG1");
    }

    #[test]
    fn conditional_blocks() {
        let t = "A{if layer_num == 1}B{elsif layer_num == 2}C{else}D{endif}E";
        assert_eq!(run(t, 1).0, "ABE");
        assert_eq!(run(t, 2).0, "ACE");
        assert_eq!(run(t, 5).0, "ADE");
        let nested = "{if layer_num > 0}x{if layer_num > 3}y{endif}z{endif}";
        assert_eq!(run(nested, 1).0, "xz");
        assert_eq!(run(nested, 4).0, "xyz");
        assert_eq!(run(nested, 0).0, "");
        // Błąd w niewybranej gałęzi nie jest zgłaszany.
        let (out, errs) = run("{if layer_num == 1}{nieznana}{endif}ok", 2);
        assert_eq!(out, "ok");
        assert!(errs.is_empty());
        assert!(!run("{if layer_num == 1}x", 1).1.is_empty());
    }
}
