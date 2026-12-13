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
        self.cfg.get(key).ok_or_else(|| ExprError::UnknownVariable(name.to_string()))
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
pub fn render(template: &str, ctx: &TemplateContext) -> (String, Vec<String>) {
    let mut out = String::with_capacity(template.len());
    let mut errors = Vec::new();
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let src = &after[..end];
        match expr::parse(src).and_then(|e| e.eval(ctx)) {
            Ok(v) => out.push_str(&format_value(&v)),
            Err(e) => {
                errors.push(format!("`{{{src}}}`: {e}"));
                out.push_str(&rest[start..start + end + 2]);
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    (out, errors)
}
