// SPDX-License-Identifier: AGPL-3.0-or-later
//! Warunki zgodności presetów Orca/PrusaSlicer (`compatible_printers_condition`), np.
//! `nozzle_diameter[0]==0.4 and printer_notes=~/.*PRINTER_VENDOR_PRUSA3D.*/`.
//! Obsługiwane: `and`/`or`/`not` (także `&&`, `||`, `!`), nawiasy, porównania
//! `== != < > <= >=`, dopasowanie wyrażenia regularnego `=~` / `!~`, liczby, napisy,
//! zmienne z indeksem `[n]`, `true`/`false`.

use indexmap::IndexMap;
use serde_json::Value as J;

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Re(String),
    Ident(String),
    Op(&'static str),
    LParen,
    RParen,
    LBracket,
    RBracket,
}

fn lex(s: &str) -> Result<Vec<Tok>, String> {
    let c: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        // Wyrażenie regularne po =~ / !~
        if ch == '/' && matches!(out.last(), Some(Tok::Op("=~" | "!~"))) {
            let mut j = i + 1;
            let mut re = String::new();
            while j < c.len() && c[j] != '/' {
                if c[j] == '\\' && j + 1 < c.len() {
                    re.push(c[j]);
                    j += 1;
                }
                re.push(c[j]);
                j += 1;
            }
            if j >= c.len() {
                return Err(i18n::tr!("unterminated regular expression"));
            }
            out.push(Tok::Re(re));
            i = j + 1;
            continue;
        }
        let two: String = c[i..(i + 2).min(c.len())].iter().collect();
        let op2 = ["==", "!=", "<=", ">=", "=~", "!~", "&&", "||"].into_iter().find(|o| *o == two);
        if let Some(o) = op2 {
            out.push(Tok::Op(o));
            i += 2;
            continue;
        }
        match ch {
            '(' => out.push(Tok::LParen),
            ')' => out.push(Tok::RParen),
            '[' => out.push(Tok::LBracket),
            ']' => out.push(Tok::RBracket),
            '<' => out.push(Tok::Op("<")),
            '>' => out.push(Tok::Op(">")),
            '!' => out.push(Tok::Op("!")),
            '"' | '\'' => {
                let mut j = i + 1;
                let mut s = String::new();
                while j < c.len() && c[j] != ch {
                    s.push(c[j]);
                    j += 1;
                }
                if j >= c.len() {
                    return Err(i18n::tr!("unterminated string"));
                }
                out.push(Tok::Str(s));
                i = j + 1;
                continue;
            }
            d if d.is_ascii_digit() || d == '.' || (d == '-' && i + 1 < c.len() && c[i + 1].is_ascii_digit()) => {
                let mut j = i + 1;
                while j < c.len() && (c[j].is_ascii_digit() || c[j] == '.' || c[j] == 'e') {
                    j += 1;
                }
                let t: String = c[i..j].iter().collect();
                out.push(Tok::Num(t.parse().map_err(|_| i18n::tr!("invalid number `{text}`", text = t))?));
                i = j;
                continue;
            }
            a if a.is_alphabetic() || a == '_' => {
                let mut j = i + 1;
                while j < c.len() && (c[j].is_alphanumeric() || c[j] == '_') {
                    j += 1;
                }
                let w: String = c[i..j].iter().collect();
                out.push(match w.as_str() {
                    "and" => Tok::Op("&&"),
                    "or" => Tok::Op("||"),
                    "not" => Tok::Op("!"),
                    _ => Tok::Ident(w),
                });
                i = j;
                continue;
            }
            other => return Err(i18n::tr!("unknown character `{ch}`", ch = other)),
        }
        i += 1;
    }
    Ok(out)
}

#[derive(Debug, Clone)]
enum V {
    Num(f64),
    Str(String),
    Bool(bool),
}

impl V {
    fn truthy(&self) -> bool {
        match self {
            V::Bool(b) => *b,
            V::Num(n) => *n != 0.0,
            V::Str(s) => !s.is_empty() && s != "0",
        }
    }
    fn as_num(&self) -> Option<f64> {
        match self {
            V::Num(n) => Some(*n),
            V::Str(s) => s.trim().trim_end_matches('%').parse().ok(),
            V::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        }
    }
    fn as_str(&self) -> String {
        match self {
            V::Num(n) => n.to_string(),
            V::Str(s) => s.clone(),
            V::Bool(b) => (if *b { "1" } else { "0" }).into(),
        }
    }
}

struct P<'a> {
    t: Vec<Tok>,
    i: usize,
    vars: &'a IndexMap<String, J>,
}

impl P<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }
    fn next(&mut self) -> Option<Tok> {
        let t = self.t.get(self.i).cloned();
        self.i += 1;
        t
    }
    fn or(&mut self) -> Result<V, String> {
        let mut l = self.and()?;
        while self.peek() == Some(&Tok::Op("||")) {
            self.i += 1;
            let r = self.and()?;
            l = V::Bool(l.truthy() || r.truthy());
        }
        Ok(l)
    }
    fn and(&mut self) -> Result<V, String> {
        let mut l = self.not()?;
        while self.peek() == Some(&Tok::Op("&&")) {
            self.i += 1;
            let r = self.not()?;
            l = V::Bool(l.truthy() && r.truthy());
        }
        Ok(l)
    }
    fn not(&mut self) -> Result<V, String> {
        if self.peek() == Some(&Tok::Op("!")) {
            self.i += 1;
            return Ok(V::Bool(!self.not()?.truthy()));
        }
        self.cmp()
    }
    fn cmp(&mut self) -> Result<V, String> {
        let l = self.atom()?;
        let op = match self.peek() {
            Some(Tok::Op(o)) if ["==", "!=", "<", ">", "<=", ">=", "=~", "!~"].contains(o) => *o,
            _ => return Ok(l),
        };
        self.i += 1;
        if op == "=~" || op == "!~" {
            let Some(Tok::Re(re)) = self.next() else { return Err(i18n::tr!("expected /regex/ after =~")) };
            let re = regex::Regex::new(&format!("(?s)^(?:{re})$")).map_err(|e| e.to_string())?;
            let m = re.is_match(&l.as_str());
            return Ok(V::Bool(if op == "=~" { m } else { !m }));
        }
        let r = self.atom()?;
        let ord = match (l.as_num(), r.as_num()) {
            (Some(a), Some(b)) if !matches!((&l, &r), (V::Str(_), V::Str(_))) => a.partial_cmp(&b),
            _ => Some(l.as_str().cmp(&r.as_str())),
        };
        let Some(ord) = ord else { return Ok(V::Bool(false)) };
        use std::cmp::Ordering::*;
        // Liczby porównujemy z tolerancją (0.4 vs 0.40000001).
        let eq = match (l.as_num(), r.as_num()) {
            (Some(a), Some(b)) if !matches!((&l, &r), (V::Str(_), V::Str(_))) => (a - b).abs() < 1e-6,
            _ => ord == Equal,
        };
        Ok(V::Bool(match op {
            "==" => eq,
            "!=" => !eq,
            "<" => ord == Less && !eq,
            ">" => ord == Greater && !eq,
            "<=" => ord != Greater || eq,
            _ => ord != Less || eq,
        }))
    }
    fn atom(&mut self) -> Result<V, String> {
        match self.next() {
            Some(Tok::Num(n)) => Ok(V::Num(n)),
            Some(Tok::Str(s)) => Ok(V::Str(s)),
            Some(Tok::LParen) => {
                let v = self.or()?;
                if self.next() != Some(Tok::RParen) {
                    return Err(i18n::tr!("missing closing bracket"));
                }
                Ok(v)
            }
            Some(Tok::Ident(name)) => {
                if name == "true" || name == "false" {
                    return Ok(V::Bool(name == "true"));
                }
                let mut idx = None;
                if self.peek() == Some(&Tok::LBracket) {
                    self.i += 1;
                    let Some(Tok::Num(n)) = self.next() else { return Err(i18n::tr!("index must be a number")) };
                    if self.next() != Some(Tok::RBracket) {
                        return Err(i18n::tr!("missing `]`"));
                    }
                    idx = Some(n as usize);
                }
                let raw = self.vars.get(&name).ok_or_else(|| i18n::tr!("Unknown variable `{name}`", name = name))?;
                let s = match raw {
                    J::Array(a) => a.get(idx.unwrap_or(0)).map(|v| super::first_str(Some(v))).unwrap_or_default(),
                    other => super::first_str(Some(other)),
                };
                Ok(match s.trim().parse::<f64>() {
                    Ok(n) if !s.trim().is_empty() => V::Num(n),
                    _ => V::Str(s),
                })
            }
            t => Err(i18n::tr!("unexpected token {token}", token = format!("{t:?}"))),
        }
    }
}

/// Wartość warunku dla ustawień drukarki; błąd, gdy warunku nie da się policzyć.
pub fn eval(cond: &str, vars: &IndexMap<String, J>) -> Result<bool, String> {
    let mut p = P { t: lex(cond)?, i: 0, vars };
    let v = p.or()?;
    if p.i != p.t.len() {
        return Err(i18n::tr!("unexpected tokens at the end of the condition"));
    }
    Ok(v.truthy())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn typical_conditions() {
        let vars: IndexMap<String, J> = [
            ("nozzle_diameter".to_string(), json!(["0.4"])),
            ("printer_notes".to_string(), json!("Notes\nPRINTER_VENDOR_PRUSA3D\nPRINTER_MODEL_MK4")),
            ("printer_model".to_string(), json!("MK4S")),
            ("single_extruder_multi_material".to_string(), json!("0")),
        ]
        .into_iter()
        .collect();
        let e = |c| eval(c, &vars).unwrap();
        assert!(e("nozzle_diameter[0]==0.4"));
        assert!(!e("nozzle_diameter[0]==0.6"));
        assert!(e("printer_notes=~/.*PRINTER_VENDOR_PRUSA3D.*/ and nozzle_diameter[0]==0.4"));
        assert!(e("printer_model==\"MK4S\" or printer_model==\"MK4\""));
        assert!(e("! single_extruder_multi_material"));
        assert!(e("printer_notes!~/.*BAMBU.*/ && (nozzle_diameter[0]>=0.3 || false)"));
        assert!(eval("unknown_var == 1", &vars).is_err());
    }
}
