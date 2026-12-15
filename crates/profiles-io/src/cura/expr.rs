// SPDX-License-Identifier: AGPL-3.0-or-later
//! Mały, bezpieczny ewaluator wyrażeń z ustawień Cury (`=layer_height * 2`,
//! `max(1, round((wall_thickness - wall_line_width_0) / wall_line_width_x) + 1)`).
//!
//! Cura zapisuje formuły jako kod Pythona (Uranium `SettingFunction`). Obsługujemy podzbiór
//! używany w `fdmprinter.def.json` i profilach: liczby, napisy, `True`/`False`/`None`, listy,
//! `+ - * / // % **`, porównania (także `in`/`not in`), `and`/`or`/`not`, `a if c else b`,
//! indeksowanie `x[0]`, funkcje `min`, `max`, `round`, `abs`, `int`, `float`, `sum`, `len`,
//! `any`, `all`, `math.ceil/floor/sqrt/radians/degrees/sin/cos/tan/atan`, `math.pi`, oraz
//! odwołania do innych ustawień, także przez `extruderValue(n, 'klucz')`,
//! `extruderValues('klucz')`, `resolveOrValue('klucz')` i `defaultExtruderPosition()`.
//! Nic nie jest wykonywane poza tym – nieznana funkcja to błąd.
//!
//! Limity chronią przed złośliwymi plikami: długość wyrażenia ([`MAX_SOURCE`]), głębokość
//! zagnieżdżenia przy parsowaniu ([`MAX_DEPTH`]) i obliczaniu ([`MAX_EVAL_DEPTH`]), liczba
//! węzłów drzewa ([`MAX_NODES`]); wyniki niebędące skończoną liczbą są błędem.

/// Najdłuższe wyrażenie (bajty).
pub const MAX_SOURCE: usize = 64 * 1024;
/// Najgłębsze zagnieżdżenie przy parsowaniu (nawiasy, listy, wywołania, operatory jednoargumentowe…).
pub const MAX_DEPTH: usize = 64;
/// Najgłębsze zagnieżdżenie przy obliczaniu (drzewo może być nieco głębsze niż rekurencja parsera).
pub const MAX_EVAL_DEPTH: usize = 128;
/// Najwięcej węzłów drzewa jednego wyrażenia.
pub const MAX_NODES: usize = 4096;

#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Num(f64),
    Bool(bool),
    Str(String),
    List(Vec<Val>),
    None,
}

impl Val {
    pub fn truthy(&self) -> bool {
        match self {
            Val::Num(x) => *x != 0.0,
            Val::Bool(b) => *b,
            Val::Str(s) => !s.is_empty(),
            Val::List(l) => !l.is_empty(),
            Val::None => false,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Val::Num(x) => Some(*x),
            Val::Bool(b) => Some(f64::from(u8::from(*b))),
            // „inf”, „nan” i podobne z pliku to nie liczby.
            Val::Str(s) => s.trim().parse::<f64>().ok().filter(|x| x.is_finite()),
            _ => None,
        }
    }

    fn num(&self) -> Result<f64, String> {
        self.as_f64().ok_or_else(|| format!("`{}` is not a number", self.text()))
    }

    /// Tekst wartości (napis bez cudzysłowów).
    pub fn text(&self) -> String {
        match self {
            Val::Num(x) => fmt_num(*x),
            Val::Bool(b) => (if *b { "True" } else { "False" }).into(),
            Val::Str(s) => s.clone(),
            Val::List(l) => format!("[{}]", l.iter().map(Val::text).collect::<Vec<_>>().join(", ")),
            Val::None => "None".into(),
        }
    }
}

fn fmt_num(x: f64) -> String {
    if x.fract() == 0.0 && x.abs() < 1e15 { format!("{}", x as i64) } else { format!("{x}") }
}

/// Źródło wartości zmiennych w wyrażeniu.
pub trait Env {
    fn lookup(&mut self, name: &str) -> Result<Val, String>;
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Name(String),
    Op(&'static str),
}

const OPS: [&str; 22] = [
    "**", "//", "==", "!=", "<=", ">=", "+", "-", "*", "/", "%", "<", ">", "(", ")", "[", "]", ",", ".", ":", "{", "}",
];

fn lex(s: &str) -> Result<Vec<Tok>, String> {
    let c: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
        } else if ch.is_ascii_digit() || (ch == '.' && c.get(i + 1).is_some_and(char::is_ascii_digit)) {
            let start = i;
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.' || c[i] == '_') {
                i += 1;
            }
            if i < c.len() && (c[i] == 'e' || c[i] == 'E') {
                let mut j = i + 1;
                if j < c.len() && (c[j] == '+' || c[j] == '-') {
                    j += 1;
                }
                if j < c.len() && c[j].is_ascii_digit() {
                    i = j;
                    while i < c.len() && c[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            let text: String = c[start..i].iter().filter(|x| **x != '_').collect();
            let x: f64 = text.parse().map_err(|_| format!("bad number `{text}`"))?;
            if !x.is_finite() {
                return Err(format!("bad number `{text}`"));
            }
            out.push(Tok::Num(x));
        } else if ch == '\'' || ch == '"' {
            let mut j = i + 1;
            let mut text = String::new();
            while j < c.len() && c[j] != ch {
                if c[j] == '\\' && j + 1 < c.len() {
                    j += 1;
                }
                text.push(c[j]);
                j += 1;
            }
            if j >= c.len() {
                return Err("unterminated string".into());
            }
            out.push(Tok::Str(text));
            i = j + 1;
        } else if ch.is_alphabetic() || ch == '_' {
            let start = i;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            out.push(Tok::Name(c[start..i].iter().collect()));
        } else {
            let two: String = c[i..(i + 2).min(c.len())].iter().collect();
            let op = OPS.iter().find(|o| o.len() == 2 && **o == two).or_else(|| {
                let one = ch.to_string();
                OPS.iter().find(|o| o.len() == 1 && **o == one)
            });
            match op {
                Some(o) => {
                    out.push(Tok::Op(o));
                    i += o.len();
                }
                None => return Err(format!("unexpected character `{ch}`")),
            }
        }
    }
    Ok(out)
}

#[derive(Debug, Clone)]
pub enum Ast {
    Lit(Val),
    Var(String),
    List(Vec<Ast>),
    Unary(&'static str, Box<Ast>),
    Bin(&'static str, Box<Ast>, Box<Ast>),
    And(Box<Ast>, Box<Ast>),
    Or(Box<Ast>, Box<Ast>),
    Not(Box<Ast>),
    Cmp(Vec<&'static str>, Vec<Ast>),
    If(Box<Ast>, Box<Ast>, Box<Ast>),
    Call(String, Vec<Ast>),
    Index(Box<Ast>, Box<Ast>),
}

struct Parser {
    t: Vec<Tok>,
    i: usize,
    /// Bieżące zagnieżdżenie i liczba utworzonych węzłów (limity [`MAX_DEPTH`], [`MAX_NODES`]).
    depth: usize,
    nodes: usize,
}

impl Parser {
    /// Wejście o poziom głębiej; błąd zamiast przepełnienia stosu przy złośliwym wejściu.
    fn enter(&mut self) -> Result<(), String> {
        self.depth += 1;
        self.nodes += 1;
        if self.depth > MAX_DEPTH {
            return Err(format!("expression nested too deeply (more than {MAX_DEPTH} levels)"));
        }
        if self.nodes > MAX_NODES {
            return Err(format!("expression too complex (more than {MAX_NODES} parts)"));
        }
        Ok(())
    }
    /// Wywołuje `f` o poziom głębiej.
    fn nested<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T, String>) -> Result<T, String> {
        self.enter()?;
        let r = f(self);
        self.depth -= 1;
        r
    }
    /// Kolejny węzeł łańcucha `a + b + c…` – liczy się do głębokości aż do końca łańcucha.
    fn chain(&mut self, links: &mut usize) -> Result<(), String> {
        *links += 1;
        self.enter()
    }
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }
    fn is_op(&self, op: &str) -> bool {
        matches!(self.peek(), Some(Tok::Op(o)) if *o == op)
    }
    fn is_kw(&self, kw: &str) -> bool {
        matches!(self.peek(), Some(Tok::Name(n)) if n == kw)
    }
    fn expect(&mut self, op: &str) -> Result<(), String> {
        if self.is_op(op) {
            self.i += 1;
            Ok(())
        } else {
            Err(format!("expected `{op}`"))
        }
    }

    fn expr(&mut self) -> Result<Ast, String> {
        self.nested(Self::expr_inner)
    }
    fn expr_inner(&mut self) -> Result<Ast, String> {
        let a = self.or()?;
        if self.is_kw("if") {
            self.i += 1;
            let cond = self.or()?;
            if !self.is_kw("else") {
                return Err("expected `else`".into());
            }
            self.i += 1;
            let b = self.expr()?;
            return Ok(Ast::If(Box::new(cond), Box::new(a), Box::new(b)));
        }
        Ok(a)
    }
    /// Łańcuch lewostronny (`a op b op c…`): każde ogniwo to poziom drzewa.
    fn left_chain(
        &mut self,
        next: fn(&mut Self) -> Result<Ast, String>,
        op: fn(&Self) -> Option<&'static str>,
        make: fn(&'static str, Ast, Ast) -> Ast,
    ) -> Result<Ast, String> {
        let mut links = 0;
        let r = (|| {
            let mut a = next(self)?;
            while let Some(o) = op(self) {
                self.chain(&mut links)?;
                self.i += 1;
                a = make(o, a, next(self)?);
            }
            Ok(a)
        })();
        self.depth -= links;
        r
    }
    fn or(&mut self) -> Result<Ast, String> {
        self.left_chain(Self::and, |p| p.is_kw("or").then_some("or"), |_, a, b| Ast::Or(Box::new(a), Box::new(b)))
    }
    fn and(&mut self) -> Result<Ast, String> {
        self.left_chain(Self::not, |p| p.is_kw("and").then_some("and"), |_, a, b| Ast::And(Box::new(a), Box::new(b)))
    }
    fn not(&mut self) -> Result<Ast, String> {
        if self.is_kw("not") {
            self.i += 1;
            return Ok(Ast::Not(Box::new(self.nested(Self::not)?)));
        }
        self.cmp()
    }
    fn cmp(&mut self) -> Result<Ast, String> {
        let first = self.arith()?;
        let mut ops = Vec::new();
        let mut args = vec![first];
        loop {
            let op = match self.peek() {
                Some(Tok::Op(o @ ("==" | "!=" | "<" | ">" | "<=" | ">="))) => *o,
                Some(Tok::Name(n)) if n == "in" => "in",
                Some(Tok::Name(n))
                    if n == "not" && matches!(self.t.get(self.i + 1), Some(Tok::Name(m)) if m == "in") =>
                {
                    self.i += 1;
                    "not in"
                }
                _ => break,
            };
            self.i += 1;
            ops.push(op);
            args.push(self.arith()?);
        }
        if ops.is_empty() { Ok(args.pop().unwrap_or(Ast::Lit(Val::None))) } else { Ok(Ast::Cmp(ops, args)) }
    }
    fn arith(&mut self) -> Result<Ast, String> {
        self.left_chain(
            Self::term,
            |p| match p.peek() {
                Some(Tok::Op(o @ ("+" | "-"))) => Some(*o),
                _ => None,
            },
            |o, a, b| Ast::Bin(o, Box::new(a), Box::new(b)),
        )
    }
    fn term(&mut self) -> Result<Ast, String> {
        self.left_chain(
            Self::factor,
            |p| match p.peek() {
                Some(Tok::Op(o @ ("*" | "/" | "//" | "%"))) => Some(*o),
                _ => None,
            },
            |o, a, b| Ast::Bin(o, Box::new(a), Box::new(b)),
        )
    }
    fn factor(&mut self) -> Result<Ast, String> {
        self.nested(Self::factor_inner)
    }
    fn factor_inner(&mut self) -> Result<Ast, String> {
        if let Some(Tok::Op(o @ ("-" | "+"))) = self.peek() {
            let o = *o;
            self.i += 1;
            return Ok(Ast::Unary(o, Box::new(self.factor()?)));
        }
        let base = self.postfix()?;
        if self.is_op("**") {
            self.i += 1;
            return Ok(Ast::Bin("**", Box::new(base), Box::new(self.factor()?)));
        }
        Ok(base)
    }
    fn postfix(&mut self) -> Result<Ast, String> {
        let mut links = 0;
        let r = (|| {
            let mut a = self.atom()?;
            loop {
                if self.is_op("(") {
                    let Ast::Var(name) = a else { return Err("only named functions can be called".into()) };
                    self.chain(&mut links)?;
                    self.i += 1;
                    let args = self.items(")")?;
                    a = Ast::Call(name, args);
                } else if self.is_op("[") {
                    self.chain(&mut links)?;
                    self.i += 1;
                    let idx = self.expr()?;
                    self.expect("]")?;
                    a = Ast::Index(Box::new(a), Box::new(idx));
                } else {
                    return Ok(a);
                }
            }
        })();
        self.depth -= links;
        r
    }
    /// Elementy listy / argumenty do zamykającego nawiasu.
    fn items(&mut self, close: &str) -> Result<Vec<Ast>, String> {
        let mut out = Vec::new();
        while !self.is_op(close) {
            out.push(self.expr()?);
            if self.is_op(",") {
                self.i += 1;
            } else {
                break;
            }
        }
        self.expect(close)?;
        Ok(out)
    }
    fn atom(&mut self) -> Result<Ast, String> {
        let tok = self.peek().cloned().ok_or("unexpected end of expression")?;
        self.i += 1;
        Ok(match tok {
            Tok::Num(x) => Ast::Lit(Val::Num(x)),
            Tok::Str(s) => Ast::Lit(Val::Str(s)),
            Tok::Name(n) => match n.as_str() {
                "True" | "true" => Ast::Lit(Val::Bool(true)),
                "False" | "false" => Ast::Lit(Val::Bool(false)),
                "None" => Ast::Lit(Val::None),
                _ => {
                    // Nazwy z kropką: `math.ceil`.
                    let mut name = n;
                    while self.is_op(".") {
                        self.i += 1;
                        match self.peek().cloned() {
                            Some(Tok::Name(m)) => {
                                self.i += 1;
                                name = format!("{name}.{m}");
                            }
                            _ => return Err("expected a name after `.`".into()),
                        }
                    }
                    Ast::Var(name)
                }
            },
            Tok::Op("(") => {
                let e = self.expr()?;
                if self.is_op(",") {
                    // Krotka – traktowana jak lista.
                    self.i += 1;
                    let mut rest = self.items(")")?;
                    rest.insert(0, e);
                    return Ok(Ast::List(rest));
                }
                self.expect(")")?;
                e
            }
            Tok::Op("[") => Ast::List(self.items("]")?),
            Tok::Op(o) => return Err(format!("unexpected `{o}`")),
        })
    }
}

/// Parsuje wyrażenie (bez początkowego `=`).
pub fn parse(src: &str) -> Result<Ast, String> {
    if src.len() > MAX_SOURCE {
        return Err(format!("expression too long (more than {} KiB)", MAX_SOURCE / 1024));
    }
    let mut p = Parser { t: lex(src)?, i: 0, depth: 0, nodes: 0 };
    let e = p.expr()?;
    if p.i != p.t.len() {
        return Err("unexpected text after the expression".into());
    }
    Ok(e)
}

/// Nazwy ustawień, do których odwołuje się wyrażenie (do raportu).
pub fn references(ast: &Ast, out: &mut Vec<String>) {
    match ast {
        Ast::Var(n) if !n.starts_with("math.") => {
            if !out.contains(n) {
                out.push(n.clone());
            }
        }
        Ast::Lit(_) | Ast::Var(_) => {}
        Ast::List(l) => l.iter().for_each(|a| references(a, out)),
        Ast::Unary(_, a) | Ast::Not(a) => references(a, out),
        Ast::Bin(_, a, b) | Ast::And(a, b) | Ast::Or(a, b) | Ast::Index(a, b) => {
            references(a, out);
            references(b, out);
        }
        Ast::Cmp(_, l) => l.iter().for_each(|a| references(a, out)),
        Ast::If(c, a, b) => {
            references(c, out);
            references(a, out);
            references(b, out);
        }
        Ast::Call(name, args) => {
            let setting = matches!(name.as_str(), "extruderValue" | "extruderValues" | "resolveOrValue");
            for a in args {
                match a {
                    Ast::Lit(Val::Str(s)) if setting => {
                        if !out.contains(s) {
                            out.push(s.clone());
                        }
                    }
                    _ => references(a, out),
                }
            }
        }
    }
}

fn cmp(op: &str, a: &Val, b: &Val) -> Result<bool, String> {
    Ok(match op {
        "==" | "!=" => {
            let eq = match (a.as_f64(), b.as_f64(), a, b) {
                (_, _, Val::Str(x), Val::Str(y)) => x == y,
                (Some(x), Some(y), _, _) => (x - y).abs() < 1e-12,
                _ => a == b,
            };
            if op == "==" { eq } else { !eq }
        }
        "in" | "not in" => {
            let found = match b {
                Val::List(l) => l.iter().any(|x| cmp("==", a, x).unwrap_or(false)),
                Val::Str(s) => s.contains(&a.text()),
                _ => return Err("`in` needs a list".into()),
            };
            if op == "in" { found } else { !found }
        }
        _ => {
            let ord = match (a, b) {
                (Val::Str(x), Val::Str(y)) => x.cmp(y),
                _ => a.num()?.partial_cmp(&b.num()?).ok_or("NaN")?,
            };
            match op {
                "<" => ord.is_lt(),
                ">" => ord.is_gt(),
                "<=" => ord.is_le(),
                _ => ord.is_ge(),
            }
        }
    })
}

/// Argumenty funkcji min/max/sum/any/all: lista albo wiele argumentów.
fn spread(args: Vec<Val>) -> Vec<Val> {
    match <[Val; 1]>::try_from(args) {
        Ok([Val::List(l)]) => l,
        Ok([v]) => vec![v],
        Err(args) => args,
    }
}

/// Zaokrąglenie jak w Pythonie 3 (połówki do parzystej).
fn py_round(x: f64, digits: i32) -> f64 {
    let m = 10f64.powi(digits.clamp(-308, 308));
    let y = x * m;
    let r = y.round();
    let r = if (y - y.trunc()).abs() == 0.5 && r % 2.0 != 0.0 { r - y.signum() } else { r };
    r / m
}

fn call(name: &str, args: &[Ast], env: &mut dyn Env, depth: usize) -> Result<Val, String> {
    // Funkcje Cury odwołujące się do ustawień po nazwie (jeden ekstruder – pozycja 0).
    let setting_arg = |i: usize| -> Result<String, String> {
        match args.get(i) {
            Some(Ast::Lit(Val::Str(s))) => Ok(s.clone()),
            _ => Err(format!("{name}: expected a setting name")),
        }
    };
    match name {
        "extruderValue" => return env.lookup(&setting_arg(1)?),
        "resolveOrValue" => return env.lookup(&setting_arg(0)?),
        "extruderValues" => return Ok(Val::List(vec![env.lookup(&setting_arg(0)?)?])),
        "defaultExtruderPosition" => return Ok(Val::Str("0".into())),
        _ => {}
    }
    let vals = args.iter().map(|a| eval_at(a, env, depth)).collect::<Result<Vec<_>, _>>()?;
    let one = || -> Result<f64, String> { vals.first().ok_or(format!("{name}: missing argument"))?.num() };
    Ok(match name {
        "min" | "max" => {
            let items = spread(vals.clone());
            let mut best: Option<f64> = None;
            for v in &items {
                let x = v.num()?;
                best = Some(match best {
                    None => x,
                    Some(b) if name == "min" => b.min(x),
                    Some(b) => b.max(x),
                });
            }
            Val::Num(best.ok_or(format!("{name}() of nothing"))?)
        }
        "sum" => Val::Num(spread(vals.clone()).iter().map(Val::num).sum::<Result<f64, _>>()?),
        "any" => Val::Bool(spread(vals.clone()).iter().any(Val::truthy)),
        "all" => Val::Bool(spread(vals.clone()).iter().all(Val::truthy)),
        "len" => match vals.first() {
            Some(Val::List(l)) => Val::Num(l.len() as f64),
            Some(Val::Str(s)) => Val::Num(s.chars().count() as f64),
            _ => return Err("len() needs a list".into()),
        },
        "round" => {
            let digits = match vals.get(1) {
                Some(d) => d.num()? as i32,
                None => 0,
            };
            Val::Num(py_round(one()?, digits))
        }
        "abs" => Val::Num(one()?.abs()),
        "int" => Val::Num(one()?.trunc()),
        "float" => Val::Num(one()?),
        "bool" => Val::Bool(vals.first().is_some_and(Val::truthy)),
        "math.ceil" => Val::Num(one()?.ceil()),
        "math.floor" => Val::Num(one()?.floor()),
        "math.sqrt" => Val::Num(one()?.sqrt()),
        "math.radians" => Val::Num(one()?.to_radians()),
        "math.degrees" => Val::Num(one()?.to_degrees()),
        "math.sin" => Val::Num(one()?.sin()),
        "math.cos" => Val::Num(one()?.cos()),
        "math.tan" => Val::Num(one()?.tan()),
        "math.atan" => Val::Num(one()?.atan()),
        _ => return Err(format!("unsupported function `{name}`")),
    })
}

/// Liczba musi być skończona (`math.sqrt(-1)`, `round(1e308, 10)`, przepełnienia…).
fn finite(v: Val) -> Result<Val, String> {
    match v {
        Val::Num(x) if !x.is_finite() => Err("result is not a finite number".into()),
        v => Ok(v),
    }
}

pub fn eval(ast: &Ast, env: &mut dyn Env) -> Result<Val, String> {
    eval_at(ast, env, 0)
}

fn eval_at(ast: &Ast, env: &mut dyn Env, depth: usize) -> Result<Val, String> {
    if depth > MAX_EVAL_DEPTH {
        return Err(format!("expression nested too deeply (more than {MAX_EVAL_DEPTH} levels)"));
    }
    finite(eval_node(ast, env, depth + 1)?)
}

fn eval_node(ast: &Ast, env: &mut dyn Env, depth: usize) -> Result<Val, String> {
    let eval = |a: &Ast, env: &mut dyn Env| eval_at(a, env, depth);
    Ok(match ast {
        Ast::Lit(v) => v.clone(),
        Ast::Var(n) if n == "math.pi" => Val::Num(std::f64::consts::PI),
        Ast::Var(n) => env.lookup(n)?,
        Ast::List(l) => Val::List(l.iter().map(|a| eval(a, env)).collect::<Result<_, _>>()?),
        Ast::Unary(op, a) => {
            let x = eval(a, env)?.num()?;
            Val::Num(if *op == "-" { -x } else { x })
        }
        Ast::Not(a) => Val::Bool(!eval(a, env)?.truthy()),
        Ast::And(a, b) => {
            let x = eval(a, env)?;
            if x.truthy() { eval(b, env)? } else { x }
        }
        Ast::Or(a, b) => {
            let x = eval(a, env)?;
            if x.truthy() { x } else { eval(b, env)? }
        }
        Ast::If(c, a, b) => {
            if eval(c, env)?.truthy() {
                eval(a, env)?
            } else {
                eval(b, env)?
            }
        }
        Ast::Cmp(ops, args) => {
            let mut left = eval(&args[0], env)?;
            for (op, arg) in ops.iter().zip(&args[1..]) {
                let right = eval(arg, env)?;
                if !cmp(op, &left, &right)? {
                    return Ok(Val::Bool(false));
                }
                left = right;
            }
            Val::Bool(true)
        }
        Ast::Bin(op, a, b) => {
            let (x, y) = (eval(a, env)?, eval(b, env)?);
            if *op == "+"
                && let (Val::Str(s), Val::Str(t)) = (&x, &y)
            {
                return Ok(Val::Str(format!("{s}{t}")));
            }
            let (x, y) = (x.num()?, y.num()?);
            let r = match *op {
                "+" => x + y,
                "-" => x - y,
                "*" => x * y,
                "/" | "//" | "%" if y == 0.0 => return Err("division by zero".into()),
                "/" => x / y,
                "//" => (x / y).floor(),
                "%" => x - y * (x / y).floor(),
                _ => x.powf(y),
            };
            if !r.is_finite() {
                return Err("result is not a finite number".into());
            }
            Val::Num(r)
        }
        Ast::Call(name, args) => call(name, args, env, depth)?,
        Ast::Index(a, i) => {
            let v = eval(a, env)?;
            let idx = eval(i, env)?.num()?;
            match v {
                Val::List(l) => {
                    let n = l.len() as i64;
                    let k = idx as i64;
                    let k = if k < 0 { n + k } else { k };
                    l.get(usize::try_from(k).map_err(|_| "index out of range")?).cloned().ok_or("index out of range")?
                }
                other if idx == 0.0 => other,
                _ => return Err("index out of range".into()),
            }
        }
    })
}

/// Wartość literalna z pliku `.inst.cfg` (bez `=`): `True`, `0.2`, `[0, 90]`, `gyroid`, G-code…
pub fn literal(text: &str) -> Val {
    let t = text.trim();
    match t {
        "True" => return Val::Bool(true),
        "False" => return Val::Bool(false),
        "None" => return Val::None,
        _ => {}
    }
    if let Ok(x) = t.parse::<f64>()
        && x.is_finite()
    {
        return Val::Num(x);
    }
    if t.starts_with('[')
        && let Ok(ast) = parse(t)
        && let Ok(v) = eval(&ast, &mut NoEnv)
    {
        return v;
    }
    Val::Str(text.to_string())
}

struct NoEnv;
impl Env for NoEnv {
    fn lookup(&mut self, name: &str) -> Result<Val, String> {
        Err(format!("unknown setting `{name}`"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct Vars(HashMap<&'static str, Val>);
    impl Env for Vars {
        fn lookup(&mut self, name: &str) -> Result<Val, String> {
            self.0.get(name).cloned().ok_or(format!("unknown setting `{name}`"))
        }
    }

    fn run(src: &str) -> Result<Val, String> {
        let mut env = Vars(HashMap::from([
            ("layer_height", Val::Num(0.2)),
            ("wall_thickness", Val::Num(1.2)),
            ("wall_line_width_0", Val::Num(0.4)),
            ("wall_line_width_x", Val::Num(0.4)),
            ("magic_spiralize", Val::Bool(false)),
            ("infill_pattern", Val::Str("gyroid".into())),
            ("speed_print", Val::Num(50.0)),
        ]));
        eval(&parse(src)?, &mut env)
    }

    #[test]
    fn arithmetic_and_functions() {
        assert_eq!(run("layer_height * 2").unwrap(), Val::Num(0.4));
        assert_eq!(run("(1 + 2) * 3 - 4 / 2").unwrap(), Val::Num(7.0));
        assert_eq!(run("7 // 2 + 7 % 2 + 2 ** 3").unwrap(), Val::Num(12.0));
        assert_eq!(run("-layer_height + 1").unwrap(), Val::Num(0.8));
        assert_eq!(run("min(3, 1, 2) + max([4, 5])").unwrap(), Val::Num(6.0));
        assert_eq!(run("math.ceil(round(0.8 / resolveOrValue('layer_height'), 4))").unwrap(), Val::Num(4.0));
        assert_eq!(run("round(2.5)").unwrap(), Val::Num(2.0));
        assert_eq!(run("extruderValue(0, 'speed_print') / 2").unwrap(), Val::Num(25.0));
        assert_eq!(run("max(extruderValues('speed_print'))").unwrap(), Val::Num(50.0));
    }

    #[test]
    fn fdmprinter_formulas() {
        // fdmprinter.def.json: wall_line_count
        let src = "1 if magic_spiralize else max(1, round((wall_thickness - wall_line_width_0) / wall_line_width_x) + 1) if wall_thickness != 0 else 0";
        assert_eq!(run(src).unwrap(), Val::Num(3.0));
        // fdmprinter.def.json: speed_travel w creality_base
        let src = "150.0 if speed_print < 60 else 250.0 if speed_print > 100 else speed_print * 2.5";
        assert_eq!(run(src).unwrap(), Val::Num(150.0));
        assert_eq!(run("'lines' if infill_pattern in ['grid', 'lines'] else 'x'").unwrap(), Val::Str("x".into()));
        assert_eq!(run("infill_pattern not in ('grid', 'lines') and not magic_spiralize").unwrap(), Val::Bool(true));
        assert_eq!(run("1 < layer_height * 10 <= 2").unwrap(), Val::Bool(true));
    }

    #[test]
    fn errors() {
        assert!(run("unknown_key * 2").unwrap_err().contains("unknown_key"));
        assert!(run("__import__('os')").unwrap_err().contains("unsupported function"));
        assert!(run("1 / 0").is_err());
        assert!(run("1 +").is_err());
        let mut refs = Vec::new();
        references(
            &parse("extruderValue(support_extruder_nr, 'support_z_distance') * layer_height").unwrap(),
            &mut refs,
        );
        assert_eq!(refs, ["support_extruder_nr", "support_z_distance", "layer_height"]);
    }

    #[test]
    fn deep_nesting_is_an_error_not_a_stack_overflow() {
        // Dawniej rekurencja bez limitu – przepełnienie stosu przy złośliwym pliku.
        for (open, close) in [("(", ")"), ("[", "]"), ("abs(", ")"), ("-", ""), ("not ", ""), ("2 ** ", "")] {
            let src = format!("{}1{}", open.repeat(100_000), close.repeat(100_000));
            let e = parse(&src).unwrap_err();
            assert!(e.contains("too deeply") || e.contains("too long"), "{open}: {e}");
            let src = format!("{}1{}", open.repeat(500), close.repeat(500));
            assert!(parse(&src).unwrap_err().contains("too deeply"), "{open}");
        }
        // Długi łańcuch `1+1+…` (drzewo głębokie bez rekurencji parsera).
        assert!(parse(&vec!["1"; 5000].join("+")).is_err());
        assert!(parse("x[0]").is_ok());
        assert!(parse(&format!("x{}", "[0]".repeat(1000))).is_err());
        // Za długie źródło.
        assert!(parse(&" ".repeat(MAX_SOURCE + 1)).unwrap_err().contains("too long"));
        // Rozsądne zagnieżdżenie działa.
        assert_eq!(run(&format!("{}1{}", "(".repeat(30), ")".repeat(30))).unwrap(), Val::Num(1.0));
        assert_eq!(run(&vec!["1"; 40].join(" + ")).unwrap(), Val::Num(40.0));
    }

    #[test]
    fn non_finite_results_are_rejected() {
        assert!(run("math.sqrt(-1)").unwrap_err().contains("finite"));
        assert!(run("round(1e300, 400)").is_err());
        assert!(run("1e999").is_err());
        assert!(run("float('inf')").is_err());
        assert!(run("float('nan') + 1").is_err());
        assert!(run("max('inf', 1)").is_err());
        assert_eq!(Val::Str("inf".into()).as_f64(), None);
        assert_eq!(Val::Str("NaN".into()).as_f64(), None);
        assert_eq!(Val::Str(" 1.5 ".into()).as_f64(), Some(1.5));
    }

    #[test]
    fn literals() {
        assert_eq!(literal("True"), Val::Bool(true));
        assert_eq!(literal(" 0.15 "), Val::Num(0.15));
        assert_eq!(literal("[0, 90]"), Val::List(vec![Val::Num(0.0), Val::Num(90.0)]));
        assert_eq!(literal("gyroid"), Val::Str("gyroid".into()));
        assert_eq!(literal("G28 ; home\nG1 Z5"), Val::Str("G28 ; home\nG1 Z5".into()));
    }
}
