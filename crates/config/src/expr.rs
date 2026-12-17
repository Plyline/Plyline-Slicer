// SPDX-License-Identifier: AGPL-3.0-or-later
//! Mały język wyrażeń, wspólny dla:
//! - warunków kompatybilności presetów (`has_tag('vendor:prusa') and nozzle_diameter[0] == 0.4`),
//! - formuł w wartościach ustawień (`=nozzle_diameter[0] * 1.125`).
//!
//! Składnia: liczby, napisy w `'...'` lub `"..."`, `true`/`false`, identyfikatory
//! (klucze ustawień), indeksowanie `x[0]`, wywołania funkcji `f(a, b)`,
//! operatory `or`/`||`, `and`/`&&`, `not`/`!`, `== != < <= > >=`, `+ - * /`,
//! jak w PrusaSlicerze/Orca: `a ? b : c`, dopasowanie `x =~ /wzorzec/` i `x !~ /wzorzec/`
//! (całego napisu), indeks `x{i}` (= `x[i]`) i krotki `(a, b)` (np. w `interpolate_table`).

use crate::value::Value;
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Error)]
pub enum ExprError {
    #[error("{}", i18n::tr!("Syntax error at position {pos}: {msg}", pos = .pos, msg = .msg))]
    Syntax { pos: usize, msg: String },
    #[error("{}", i18n::tr!("Unknown variable `{name}`", name = .0))]
    UnknownVariable(String),
    #[error("{}", i18n::tr!("Unknown function `{name}`", name = .0))]
    UnknownFunction(String),
    #[error("{0}")]
    Type(String),
    #[error("{}", i18n::tr!("Formula cycle: {chain}", chain = .0))]
    Cycle(String),
}

/// Źródło zmiennych dla ewaluacji.
pub trait EvalContext {
    fn var(&self, name: &str) -> Result<Value, ExprError>;
    fn has_tag(&self, _tag: &str) -> bool {
        false
    }
    /// Czy indeks poza listą zmiennej `var` daje pierwszy element zamiast błędu (szablony
    /// G-code: wartości na ekstruder, jak `ConfigOptionVector::get_at` w OrcaSlicerze).
    fn lenient_index(&self, _var: &str) -> bool {
        false
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Lit(Value),
    Var(String),
    Index(Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
    Not(Box<Expr>),
    Neg(Box<Expr>),
    Bin(BinOp, Box<Expr>, Box<Expr>),
    /// `warunek ? tak : nie`
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    /// Krotka `(a, b, …)` – lista wartości.
    Tuple(Vec<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BinOp {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Match,
    NotMatch,
}

// ---------------------------------------------------------------- lexer

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64, bool), // (wartość, czy całkowita)
    Str(String),
    Ident(String),
    Op(&'static str),
    LParen,
    RParen,
    LBracket,
    RBracket,
    Comma,
}

fn lex(src: &str) -> Result<Vec<(usize, Tok)>, ExprError> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let err = |pos, msg: &str| ExprError::Syntax { pos, msg: msg.to_string() };
    while i < chars.len() {
        let c = chars[i];
        let start = i;
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && chars.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let text: String = chars[start..i].iter().collect();
            let n: f64 = text.parse().map_err(|_| err(start, &i18n::tr!("invalid number")))?;
            out.push((start, Tok::Num(n, !text.contains('.'))));
            continue;
        }
        if c == '\'' || c == '"' {
            i += 1;
            let mut s = String::new();
            while i < chars.len() && chars[i] != c {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    i += 1;
                }
                s.push(chars[i]);
                i += 1;
            }
            if i >= chars.len() {
                return Err(err(start, &i18n::tr!("unterminated string")));
            }
            i += 1;
            out.push((start, Tok::Str(s)));
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            out.push((start, Tok::Ident(chars[start..i].iter().collect())));
            continue;
        }
        // Wzorzec `/…/` po `=~` / `!~`.
        if c == '/' && matches!(out.last(), Some((_, Tok::Op("=~" | "!~")))) {
            i += 1;
            let mut s = String::new();
            while i < chars.len() && chars[i] != '/' {
                if chars[i] == '\\' && chars.get(i + 1) == Some(&'/') {
                    i += 1;
                }
                s.push(chars[i]);
                i += 1;
            }
            if i >= chars.len() {
                return Err(err(start, &i18n::tr!("unterminated pattern")));
            }
            i += 1;
            out.push((start, Tok::Str(s)));
            continue;
        }
        let two: String = chars[i..(i + 2).min(chars.len())].iter().collect();
        let op2 = ["==", "!=", "<=", ">=", "&&", "||", "=~", "!~"].into_iter().find(|o| *o == two);
        if let Some(op) = op2 {
            out.push((start, Tok::Op(op)));
            i += 2;
            continue;
        }
        let tok = match c {
            '(' => Tok::LParen,
            ')' => Tok::RParen,
            // `x{i}` – dawna składnia indeksu PrusaSlicera.
            '[' | '{' => Tok::LBracket,
            ']' | '}' => Tok::RBracket,
            ',' => Tok::Comma,
            '?' => Tok::Op("?"),
            ':' => Tok::Op(":"),
            '<' => Tok::Op("<"),
            '>' => Tok::Op(">"),
            '+' => Tok::Op("+"),
            '-' => Tok::Op("-"),
            '*' => Tok::Op("*"),
            '/' => Tok::Op("/"),
            '%' => Tok::Op("%"),
            '!' => Tok::Op("!"),
            _ => return Err(err(start, &i18n::tr!("unexpected character `{ch}`", ch = c))),
        };
        out.push((start, tok));
        i += 1;
    }
    Ok(out)
}

// ---------------------------------------------------------------- parser

struct Parser {
    toks: Vec<(usize, Tok)>,
    pos: usize,
    len: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos).map(|(_, t)| t)
    }
    fn here(&self) -> usize {
        self.toks.get(self.pos).map(|(p, _)| *p).unwrap_or(self.len)
    }
    fn bump(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).map(|(_, t)| t.clone());
        self.pos += 1;
        t
    }
    fn err(&self, msg: &str) -> ExprError {
        ExprError::Syntax { pos: self.here(), msg: msg.to_string() }
    }
    fn is_word(&self, w: &str) -> bool {
        matches!(self.peek(), Some(Tok::Ident(s)) if s == w)
    }
    fn is_op(&self, o: &str) -> bool {
        matches!(self.peek(), Some(Tok::Op(s)) if *s == o)
    }

    fn ternary(&mut self) -> Result<Expr, ExprError> {
        let c = self.or()?;
        if !self.is_op("?") {
            return Ok(c);
        }
        self.bump();
        let yes = self.ternary()?;
        if !self.is_op(":") {
            return Err(self.err(&i18n::tr!("expected `:`")));
        }
        self.bump();
        let no = self.ternary()?;
        Ok(Expr::Cond(Box::new(c), Box::new(yes), Box::new(no)))
    }
    fn or(&mut self) -> Result<Expr, ExprError> {
        let mut lhs = self.and()?;
        while self.is_word("or") || self.is_op("||") {
            self.bump();
            lhs = Expr::Bin(BinOp::Or, Box::new(lhs), Box::new(self.and()?));
        }
        Ok(lhs)
    }
    fn and(&mut self) -> Result<Expr, ExprError> {
        let mut lhs = self.not()?;
        while self.is_word("and") || self.is_op("&&") {
            self.bump();
            lhs = Expr::Bin(BinOp::And, Box::new(lhs), Box::new(self.not()?));
        }
        Ok(lhs)
    }
    fn not(&mut self) -> Result<Expr, ExprError> {
        if self.is_word("not") || self.is_op("!") {
            self.bump();
            return Ok(Expr::Not(Box::new(self.not()?)));
        }
        self.cmp()
    }
    fn cmp(&mut self) -> Result<Expr, ExprError> {
        let lhs = self.add()?;
        let op = match self.peek() {
            Some(Tok::Op("==")) => BinOp::Eq,
            Some(Tok::Op("!=")) => BinOp::Ne,
            Some(Tok::Op("<")) => BinOp::Lt,
            Some(Tok::Op("<=")) => BinOp::Le,
            Some(Tok::Op(">")) => BinOp::Gt,
            Some(Tok::Op(">=")) => BinOp::Ge,
            Some(Tok::Op("=~")) => BinOp::Match,
            Some(Tok::Op("!~")) => BinOp::NotMatch,
            _ => return Ok(lhs),
        };
        self.bump();
        Ok(Expr::Bin(op, Box::new(lhs), Box::new(self.add()?)))
    }
    fn add(&mut self) -> Result<Expr, ExprError> {
        let mut lhs = self.mul()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Op("+")) => BinOp::Add,
                Some(Tok::Op("-")) => BinOp::Sub,
                _ => return Ok(lhs),
            };
            self.bump();
            lhs = Expr::Bin(op, Box::new(lhs), Box::new(self.mul()?));
        }
    }
    fn mul(&mut self) -> Result<Expr, ExprError> {
        let mut lhs = self.unary()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Op("*")) => BinOp::Mul,
                Some(Tok::Op("/")) => BinOp::Div,
                Some(Tok::Op("%")) => BinOp::Mod,
                _ => return Ok(lhs),
            };
            self.bump();
            lhs = Expr::Bin(op, Box::new(lhs), Box::new(self.unary()?));
        }
    }
    fn unary(&mut self) -> Result<Expr, ExprError> {
        if self.is_op("-") {
            self.bump();
            return Ok(Expr::Neg(Box::new(self.unary()?)));
        }
        if self.is_op("+") {
            self.bump();
            return self.unary();
        }
        self.postfix()
    }
    fn postfix(&mut self) -> Result<Expr, ExprError> {
        let mut e = self.primary()?;
        while self.peek() == Some(&Tok::LBracket) {
            self.bump();
            let idx = self.ternary()?;
            if self.bump() != Some(Tok::RBracket) {
                return Err(self.err(&i18n::tr!("expected `]`")));
            }
            e = Expr::Index(Box::new(e), Box::new(idx));
        }
        Ok(e)
    }
    fn primary(&mut self) -> Result<Expr, ExprError> {
        match self.bump() {
            Some(Tok::Num(n, true)) if n.abs() < i64::MAX as f64 => Ok(Expr::Lit(Value::Int(n as i64))),
            Some(Tok::Num(n, _)) => Ok(Expr::Lit(Value::Float(n))),
            Some(Tok::Str(s)) => Ok(Expr::Lit(Value::Str(s))),
            Some(Tok::LParen) => {
                let e = self.ternary()?;
                if self.peek() == Some(&Tok::Comma) {
                    let mut items = vec![e];
                    while self.peek() == Some(&Tok::Comma) {
                        self.bump();
                        items.push(self.ternary()?);
                    }
                    if self.bump() != Some(Tok::RParen) {
                        return Err(self.err(&i18n::tr!("expected `)`")));
                    }
                    return Ok(Expr::Tuple(items));
                }
                if self.bump() != Some(Tok::RParen) {
                    return Err(self.err(&i18n::tr!("expected `)`")));
                }
                Ok(e)
            }
            Some(Tok::Ident(name)) => match name.as_str() {
                "true" => Ok(Expr::Lit(Value::Bool(true))),
                "false" => Ok(Expr::Lit(Value::Bool(false))),
                _ if self.peek() == Some(&Tok::LParen) => {
                    self.bump();
                    let mut args = Vec::new();
                    if self.peek() != Some(&Tok::RParen) {
                        loop {
                            args.push(self.ternary()?);
                            if self.peek() == Some(&Tok::Comma) {
                                self.bump();
                            } else {
                                break;
                            }
                        }
                    }
                    if self.bump() != Some(Tok::RParen) {
                        return Err(self.err(&i18n::tr!("expected `)`")));
                    }
                    Ok(Expr::Call(name, args))
                }
                _ => Ok(Expr::Var(name)),
            },
            _ => {
                self.pos -= 1;
                Err(self.err(&i18n::tr!("expected a value")))
            }
        }
    }
}

pub fn parse(src: &str) -> Result<Expr, ExprError> {
    let toks = lex(src)?;
    let mut p = Parser { toks, pos: 0, len: src.len() };
    let e = p.ternary()?;
    if p.pos < p.toks.len() {
        return Err(p.err(&i18n::tr!("unexpected characters after the end of the expression")));
    }
    Ok(e)
}

impl Expr {
    /// Wszystkie zmienne użyte w wyrażeniu (do analizy zależności i walidacji).
    pub fn variables(&self, out: &mut Vec<String>) {
        match self {
            Expr::Lit(_) => {}
            Expr::Var(v) => out.push(v.clone()),
            Expr::Index(a, b) | Expr::Bin(_, a, b) => {
                a.variables(out);
                b.variables(out);
            }
            Expr::Call(_, args) | Expr::Tuple(args) => args.iter().for_each(|a| a.variables(out)),
            Expr::Not(a) | Expr::Neg(a) => a.variables(out),
            Expr::Cond(c, a, b) => {
                c.variables(out);
                a.variables(out);
                b.variables(out);
            }
        }
    }

    pub fn eval(&self, ctx: &dyn EvalContext) -> Result<Value, ExprError> {
        match self {
            Expr::Lit(v) => Ok(v.clone()),
            Expr::Var(name) => ctx.var(name),
            Expr::Index(target, idx) => {
                let t = target.eval(ctx)?;
                let lenient = matches!(target.as_ref(), Expr::Var(n) if ctx.lenient_index(n));
                let i = num(&idx.eval(ctx)?)?;
                if i < 0.0 || i.fract() != 0.0 {
                    return Err(ExprError::Type(i18n::tr!("invalid index {i}", i = i)));
                }
                let i = i as usize;
                match t {
                    Value::List(items) if lenient && i >= items.len() && !items.is_empty() => {
                        Ok(items[0].clone())
                    }
                    Value::List(items) => items.get(i).cloned().ok_or_else(|| {
                        ExprError::Type(i18n::tr!("index {i} out of range (length {len})", i = i, len = items.len()))
                    }),
                    // Skalar jak lista jednoelementowa: `nozzle_diameter[0]` działa też dla 1 ekstrudera.
                    scalar if i == 0 || lenient => Ok(scalar),
                    _ => Err(ExprError::Type(i18n::tr!("index {i} on a scalar value", i = i))),
                }
            }
            Expr::Not(e) => Ok(Value::Bool(!truthy(&e.eval(ctx)?)?)),
            Expr::Neg(e) => match e.eval(ctx)? {
                Value::Int(i) => Ok(Value::Int(-i)),
                v => Ok(Value::Float(-num(&v)?)),
            },
            Expr::Bin(BinOp::Or, a, b) => Ok(Value::Bool(truthy(&a.eval(ctx)?)? || truthy(&b.eval(ctx)?)?)),
            Expr::Bin(BinOp::And, a, b) => Ok(Value::Bool(truthy(&a.eval(ctx)?)? && truthy(&b.eval(ctx)?)?)),
            Expr::Bin(op, a, b) => binop(*op, a.eval(ctx)?, b.eval(ctx)?),
            Expr::Call(name, args) => call(name, args, ctx),
            Expr::Cond(c, a, b) => {
                if cond_truthy(&c.eval(ctx)?) {
                    a.eval(ctx)
                } else {
                    b.eval(ctx)
                }
            }
            Expr::Tuple(items) => Ok(Value::List(items.iter().map(|e| e.eval(ctx)).collect::<Result<_, _>>()?)),
        }
    }
}

fn num(v: &Value) -> Result<f64, ExprError> {
    match v {
        Value::Int(_) | Value::Float(_) => Ok(v.as_f64().unwrap()),
        // Lista w kontekście liczby: pierwszy element (Orca: `nozzle_diameter == 0.4` przy jednym
        // ekstruderze).
        Value::List(l) if matches!(l.first(), Some(Value::Int(_) | Value::Float(_))) => num(&l[0]),
        _ => Err(ExprError::Type(i18n::tr!("expected a number, got {ty} `{value}`", ty = v.type_name(), value = v))),
    }
}

fn truthy(v: &Value) -> Result<bool, ExprError> {
    match v {
        Value::Bool(b) => Ok(*b),
        _ => Err(ExprError::Type(i18n::tr!("expected a boolean, got {ty} `{value}`", ty = v.type_name(), value = v))),
    }
}

/// Warunek `?:`: jak w PrusaSlicerze także liczba (≠ 0) i napis (niepusty).
fn cond_truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Int(i) => *i != 0,
        Value::Float(f) => *f != 0.0,
        Value::Str(s) => !s.is_empty(),
        Value::List(l) => l.first().is_some_and(cond_truthy),
    }
}

const EPS: f64 = 1e-9;

fn binop(op: BinOp, a: Value, b: Value) -> Result<Value, ExprError> {
    use BinOp::*;
    match op {
        Eq | Ne => {
            let eq = match (&a, &b) {
                (Value::Str(x), Value::Str(y)) => x == y,
                (Value::Bool(x), Value::Bool(y)) => x == y,
                // Orca: `enable_pressure_advance[0] == "true"`.
                (Value::Bool(_), Value::Str(_)) | (Value::Str(_), Value::Bool(_)) => a.to_string() == b.to_string(),
                _ => (num(&a)? - num(&b)?).abs() < EPS,
            };
            Ok(Value::Bool(if op == Eq { eq } else { !eq }))
        }
        Lt | Le | Gt | Ge => {
            let (x, y) = (num(&a)?, num(&b)?);
            Ok(Value::Bool(match op {
                Lt => x < y - EPS,
                Le => x <= y + EPS,
                Gt => x > y + EPS,
                _ => x >= y - EPS,
            }))
        }
        Match | NotMatch => {
            let text = match &a {
                Value::List(l) => l.first().map(|v| v.to_string()).unwrap_or_default(),
                v => v.to_string(),
            };
            let pattern = b.as_str().ok_or_else(|| ExprError::Type("=~ wymaga wzorca".into()))?;
            // Jak w PrusaSlicerze: dopasowanie całego napisu, `.` obejmuje też nowe linie.
            let re = regex::Regex::new(&format!("(?s)^(?:{pattern})$"))
                .map_err(|e| ExprError::Type(i18n::tr!("pattern /{pattern}/: {err}", pattern = pattern, err = e)))?;
            Ok(Value::Bool(re.is_match(&text) == (op == Match)))
        }
        // Łączenie napisów; PrusaSlicer zamienia też liczbę na napis (`"G1 F" + speed`).
        Add if matches!((&a, &b), (Value::Str(_), _) | (_, Value::Str(_))) => Ok(Value::Str(format!("{a}{b}"))),
        Add | Sub | Mul => {
            if let (Value::Int(x), Value::Int(y)) = (&a, &b) {
                let r = match op {
                    Add => x.checked_add(*y),
                    Sub => x.checked_sub(*y),
                    _ => x.checked_mul(*y),
                };
                if let Some(r) = r {
                    return Ok(Value::Int(r));
                }
            }
            let (x, y) = (num(&a)?, num(&b)?);
            Ok(Value::Float(match op {
                Add => x + y,
                Sub => x - y,
                _ => x * y,
            }))
        }
        Div => {
            let (x, y) = (num(&a)?, num(&b)?);
            if y == 0.0 {
                return Err(ExprError::Type(i18n::tr!("division by zero")));
            }
            Ok(Value::Float(x / y))
        }
        // Reszta z dzielenia (PrusaSlicer/Orca `%`); znak jak w C++.
        Mod => {
            let zero = || ExprError::Type(i18n::tr!("division by zero"));
            if let (Value::Int(x), Value::Int(y)) = (&a, &b) {
                return match x.checked_rem(*y) {
                    Some(r) => Ok(Value::Int(r)),
                    None if *y == 0 => Err(zero()),
                    None => Err(ExprError::Type(i18n::tr!("number out of range"))),
                };
            }
            let (x, y) = (num(&a)?, num(&b)?);
            if y == 0.0 {
                return Err(zero());
            }
            Ok(Value::Float(x % y))
        }
        Or | And => unreachable!("obsłużone z leniwą ewaluacją"),
    }
}

fn call(name: &str, args: &[Expr], ctx: &dyn EvalContext) -> Result<Value, ExprError> {
    let vals = || args.iter().map(|a| a.eval(ctx)).collect::<Result<Vec<_>, _>>();
    let arity = |n: usize| {
        if args.len() == n {
            Ok(())
        } else {
            Err(ExprError::Type(i18n::tr!(
                "`{name}` takes {n} arguments, {given} given",
                name = name,
                n = n,
                given = args.len()
            )))
        }
    };
    match name {
        "has_tag" => {
            arity(1)?;
            let v = args[0].eval(ctx)?;
            let tag = v.as_str().ok_or_else(|| ExprError::Type(i18n::tr!("has_tag requires a string")))?;
            Ok(Value::Bool(ctx.has_tag(tag)))
        }
        "min" | "max" => {
            let v = vals()?;
            if v.is_empty() {
                return Err(ExprError::Type(i18n::tr!("`{name}` requires arguments", name = name)));
            }
            let mut best = v[0].clone();
            for x in &v[1..] {
                let better = if name == "min" { num(x)? < num(&best)? } else { num(x)? > num(&best)? };
                if better {
                    best = x.clone();
                }
            }
            Ok(best)
        }
        "abs" => {
            arity(1)?;
            match args[0].eval(ctx)? {
                Value::Int(i) => Ok(Value::Int(i.abs())),
                v => Ok(Value::Float(num(&v)?.abs())),
            }
        }
        "round" | "floor" | "ceil" => {
            arity(1)?;
            let x = num(&args[0].eval(ctx)?)?;
            let r = match name {
                "round" => x.round(),
                "floor" => x.floor(),
                _ => x.ceil(),
            };
            Ok(Value::Int(r as i64))
        }
        // PrusaSlicer: `is_nil(x)` – wartość nieustawiona (tu: nieznana zmienna).
        "is_nil" => {
            arity(1)?;
            match args[0].eval(ctx) {
                Ok(_) => Ok(Value::Bool(false)),
                Err(ExprError::UnknownVariable(_)) => Ok(Value::Bool(true)),
                Err(e) => Err(e),
            }
        }
        "len" | "size" => {
            arity(1)?;
            match args[0].eval(ctx)? {
                Value::List(l) => Ok(Value::Int(l.len() as i64)),
                Value::Str(s) => Ok(Value::Int(s.chars().count() as i64)),
                _ => Ok(Value::Int(1)),
            }
        }
        "contains" => {
            arity(2)?;
            let v = vals()?;
            Ok(Value::Bool(match (&v[0], &v[1]) {
                (Value::Str(h), Value::Str(n)) => h.contains(n.as_str()),
                (Value::List(items), needle) => items.contains(needle),
                _ => return Err(ExprError::Type(i18n::tr!("usage: contains(string or list, value)"))),
            }))
        }
        "interpolate_table" => {
            // interpolate_table(x, (x0, y0), (x1, y1), …) – interpolacja liniowa, poza tabelą skrajne y.
            let v = vals()?;
            let x =
                num(v.first().ok_or_else(|| ExprError::Type(i18n::tr!("interpolate_table requires arguments")))?)?;
            let mut pts = Vec::new();
            for p in &v[1..] {
                match p {
                    Value::List(l) if l.len() == 2 => pts.push((num(&l[0])?, num(&l[1])?)),
                    _ => return Err(ExprError::Type(i18n::tr!("interpolate_table: expected (x, y) pairs"))),
                }
            }
            let (Some(first), Some(last)) = (pts.first(), pts.last()) else {
                return Err(ExprError::Type(i18n::tr!("interpolate_table: empty table")));
            };
            if x <= first.0 {
                return Ok(Value::Float(first.1));
            }
            for w in pts.windows(2) {
                let ((x0, y0), (x1, y1)) = (w[0], w[1]);
                if x <= x1 {
                    let t = if x1 > x0 { (x - x0) / (x1 - x0) } else { 1.0 };
                    return Ok(Value::Float(y0 + (y1 - y0) * t));
                }
            }
            Ok(Value::Float(last.1))
        }
        // PrusaSlicer: `one_of(wartość, "A", "B", …)` – równa któremuś (albo pasuje jak wzorzec).
        "one_of" => {
            let v = vals()?;
            let Some((first, rest)) = v.split_first() else {
                return Err(ExprError::Type(i18n::tr!("`{name}` requires arguments", name = name)));
            };
            let text = match first {
                Value::List(l) => l.first().map(|x| x.to_string()).unwrap_or_default(),
                x => x.to_string(),
            };
            Ok(Value::Bool(rest.iter().any(|p| {
                let p = p.to_string();
                p == text || regex::Regex::new(&format!("(?s)^(?:{p})$")).is_ok_and(|re| re.is_match(&text))
            })))
        }
        "int" => {
            arity(1)?;
            Ok(Value::Int(num(&args[0].eval(ctx)?)?.trunc() as i64))
        }
        // PrusaSlicer: `random(min, max)`. Tu deterministycznie (powtarzalny G-code): środek
        // przedziału, dla liczb całkowitych zaokrąglony w dół.
        "random" => {
            arity(2)?;
            let v = vals()?;
            match (&v[0], &v[1]) {
                (Value::Int(a), Value::Int(b)) => Ok(Value::Int(((*a as i128 + *b as i128).div_euclid(2)) as i64)),
                (a, b) => Ok(Value::Float((num(a)? + num(b)?) / 2.0)),
            }
        }
        // PrusaSlicer: `digits(x, cyfry, miejsca_po_przecinku)` – napis wyrównany spacjami,
        // `zdigits` – zerami.
        "digits" | "zdigits" => {
            if !(1..=3).contains(&args.len()) {
                return Err(ExprError::Type(i18n::tr!("usage: {name}(value, digits, decimals)", name = name)));
            }
            let v = vals()?;
            let x = num(&v[0])?;
            // Szerokość do 64 znaków (napis bez końca z błędnego szablonu).
            let width = v.get(1).map(num).transpose()?.unwrap_or(0.0).clamp(0.0, 64.0) as usize;
            let dec = v.get(2).map(num).transpose()?.unwrap_or(0.0).clamp(0.0, 20.0) as usize;
            let total = if dec > 0 { width + dec + 1 } else { width };
            Ok(Value::Str(if name == "zdigits" { format!("{x:0total$.dec$}") } else { format!("{x:total$.dec$}") }))
        }
        _ => Err(ExprError::UnknownFunction(name.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct Ctx(HashMap<&'static str, Value>, Vec<&'static str>);
    impl EvalContext for Ctx {
        fn var(&self, name: &str) -> Result<Value, ExprError> {
            self.0.get(name).cloned().ok_or_else(|| ExprError::UnknownVariable(name.into()))
        }
        fn has_tag(&self, tag: &str) -> bool {
            self.1.contains(&tag)
        }
    }

    fn ctx() -> Ctx {
        let mut m = HashMap::new();
        m.insert("nozzle_diameter", Value::List(vec![Value::Float(0.4), Value::Float(0.6)]));
        m.insert("layer_height", Value::Float(0.2));
        m.insert("wall_loops", Value::Int(2));
        m.insert("gcode_flavor", Value::Str("klipper".into()));
        Ctx(m, vec!["vendor:prusa", "nozzle:0.4"])
    }

    fn ev(s: &str) -> Value {
        parse(s).unwrap().eval(&ctx()).unwrap()
    }

    #[test]
    fn arithmetic_and_precedence() {
        assert_eq!(ev("1 + 2 * 3"), Value::Int(7));
        assert_eq!(ev("(1 + 2) * 3"), Value::Int(9));
        assert_eq!(ev("-wall_loops + 1"), Value::Int(-1));
        assert_eq!(ev("7 / 2"), Value::Float(3.5));
        assert_eq!(ev("nozzle_diameter[0] * 1.125").as_f64().unwrap(), 0.45);
    }

    #[test]
    fn compatibility_conditions() {
        assert_eq!(ev("has_tag('vendor:prusa') and nozzle_diameter[0] == 0.4"), Value::Bool(true));
        assert_eq!(ev("has_tag(\"vendor:bambu\") or not (layer_height > 0.1)"), Value::Bool(false));
        assert_eq!(ev("gcode_flavor == 'klipper' && nozzle_diameter[1] >= 0.6"), Value::Bool(true));
        assert_eq!(ev("contains(nozzle_diameter, 0.6)"), Value::Bool(true));
    }

    #[test]
    fn index_of_scalar_zero_is_scalar() {
        assert_eq!(ev("layer_height[0]"), Value::Float(0.2));
        assert!(parse("layer_height[1]").unwrap().eval(&ctx()).is_err());
    }

    #[test]
    fn prusaslicer_syntax() {
        let c = ctx();
        let e = |s: &str| parse(s).and_then(|x| x.eval(&c)).unwrap();
        assert_eq!(e("1 < 2 ? 10 : 20"), Value::Int(10));
        assert_eq!(e("0 ? 1 : 2 > 1 ? 3 : 4"), Value::Int(3));
        assert_eq!(e("'PETG' =~ /.*PET.*/"), Value::Bool(true));
        assert_eq!(e("'PLA' =~ /FLEX|TPU/"), Value::Bool(false));
        assert_eq!(e("'a\nMK4S\nb' =~ /.*MK4S.*/"), Value::Bool(true));
        assert_eq!(e("'PLA' == 'PLA' ? 1 : 0"), Value::Int(1));
        assert_eq!(e("interpolate_table(700, (0,4000), (1400,2500), (20000,2500))"), Value::Float(3250.0));
        assert_eq!(e("interpolate_table(-5, (0,4000), (1400,2500))"), Value::Float(4000.0));
        assert_eq!(e("max(1, 2){0}"), Value::Int(2));
    }

    #[test]
    fn functions() {
        assert_eq!(ev("7 % 3"), Value::Int(1));
        assert!(parse("7 % 0").unwrap().eval(&ctx()).is_err());
        assert_eq!(ev("random(-3, 4)"), Value::Int(0));
        assert_eq!(ev("len(digits(1, 1000))"), Value::Int(64));
        assert_eq!(ev("+0.5 * 2"), Value::Float(1.0));
        assert_eq!(ev("random(2, 8)"), Value::Int(5));
        assert_eq!(ev("digits(3.14159, 0, 2)"), Value::Str("3.14".into()));
        assert_eq!(ev("zdigits(7, 3)"), Value::Str("007".into()));
        assert_eq!(ev("int(2.9)"), Value::Int(2));
        assert_eq!(ev("one_of('PETG', 'PLA', 'PET.*')"), Value::Bool(true));
        assert_eq!(ev("one_of('ABS', 'PLA', 'TPU')"), Value::Bool(false));
        assert_eq!(ev("max(1, 2.5, 2)"), Value::Float(2.5));
        assert_eq!(ev("round(2.6)"), Value::Int(3));
        assert_eq!(ev("len(nozzle_diameter)"), Value::Int(2));
    }

    #[test]
    fn errors() {
        assert!(matches!(parse("1 +"), Err(ExprError::Syntax { .. })));
        assert!(matches!(parse("(1"), Err(ExprError::Syntax { .. })));
        assert!(matches!(parse("a b"), Err(ExprError::Syntax { .. })));
        assert!(matches!(parse("x").unwrap().eval(&ctx()), Err(ExprError::UnknownVariable(_))));
        assert!(matches!(parse("foo(1)").unwrap().eval(&ctx()), Err(ExprError::UnknownFunction(_))));
        assert!(matches!(parse("1 and true").unwrap().eval(&ctx()), Err(ExprError::Type(_))));
    }

    #[test]
    fn variables_listed() {
        let mut v = Vec::new();
        parse("a[0] * b + min(c, 1)").unwrap().variables(&mut v);
        assert_eq!(v, vec!["a", "b", "c"]);
    }
}
