// SPDX-License-Identifier: AGPL-3.0-or-later
//! Drukarki IDEX/IQEX (niezależne karetki): tryby kopii i lustra jak w OrcaSlicerze
//! (`IMEXHelpers.cpp`, `IMEXZones.cpp`, `GCode.cpp`).
//!
//! Model Orki: slicer tnie tylko część w strefie głównego narzędzia (lewa połowa stołu przy
//! dwóch głowicach), a drugą kopię – przesuniętą albo odbitą – drukuje firmware drugiej
//! karetki po poleceniu trybu (`SET_PRINT_MODE MODE=COPY`, `M605 S2`…) z `imex_mode_gcodes`.
//! Slicer odpowiada za: wybór trybu i jego G-code, ograniczenie modeli do strefy głównej
//! (z pasem kolizji karetek w trybie lustra), temperatury i PA dysz pomocniczych (nie dostają
//! zmian narzędzia) i opcjonalne przesunięcie współrzędnych do środka strefy, gdy strefy
//! rozmieszcza firmware (`imex_firmware_managed_zones`).

use config::{ResolvedConfig, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Zastrzeżona nazwa trybu jednej karetki (Orca `kImexPrimaryMode`).
pub const PRIMARY: &str = "primary";

/// Najwięcej narzędzi w opisie trybu (Orca `MAXIMUM_EXTRUDER_NUMBER`).
const MAX_TOOLS: usize = 64;

/// Rola narzędzia w trybie: `P` główne, `C` kopia, `M` lustro, `S` partner wielokolorowy na
/// suwnicy głównego (Orca `ImexRole`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    Primary,
    Copy,
    Mirror,
    Span,
}

impl Role {
    /// Rola z litery po dwukropku; nieznana – kopia (Orca `imex_role_from_suffix`).
    fn from_suffix(s: &str) -> Role {
        match s {
            "P" => Role::Primary,
            "M" => Role::Mirror,
            "S" => Role::Span,
            _ => Role::Copy,
        }
    }
}

/// Narzędzia trybu z tekstu „0:P,1:C,2:M” (fizyczne numery od 0); numer bez roli to kopia,
/// niepoprawne pozycje są pomijane (Orca `parse_imex_active_tools`).
pub fn parse_active_tools(s: &str) -> Vec<(usize, Role)> {
    s.split(',')
        .filter_map(|tok| {
            let tok: String = tok.chars().filter(|c| !c.is_whitespace()).collect();
            if tok.is_empty() {
                return None;
            }
            let (idx, role) = match tok.split_once(':') {
                Some((i, r)) => (i.to_string(), Role::from_suffix(r)),
                None => (tok, Role::Copy),
            };
            let i = idx.parse::<usize>().ok().filter(|i| *i < MAX_TOOLS)?;
            Some((i, role))
        })
        .collect()
}

/// Główne narzędzie trybu: pierwsze z `:P`, inaczej pierwsze bez roli (Orca
/// `imex_primary_tool_for_mode`).
pub fn primary_tool(s: &str) -> Option<usize> {
    let mut first_bare = None;
    for tok in s.split(',') {
        let tok: String = tok.chars().filter(|c| !c.is_whitespace()).collect();
        if tok.is_empty() {
            continue;
        }
        match tok.split_once(':') {
            Some((i, r)) => {
                if let Ok(i) = i.parse::<usize>()
                    && Role::from_suffix(r) == Role::Primary
                {
                    return Some(i);
                }
            }
            None => {
                if let Ok(i) = tok.parse::<usize>() {
                    first_bare.get_or_insert(i);
                }
            }
        }
    }
    first_bare
}

/// Wiersze listy (nazwy trybów, narzędzia trybów): jeden tryb na wiersz, pozycja = numer trybu.
pub fn split_lines(s: &str) -> Vec<String> {
    let mut v: Vec<String> = s.split('\n').map(|l| l.trim_end_matches('\r').trim().to_string()).collect();
    while v.last().is_some_and(String::is_empty) {
        v.pop();
    }
    v
}

/// G-code trybów: jeden tryb na wiersz, `\n` (dwa znaki) w wierszu to nowa linia skryptu.
pub fn split_gcodes(s: &str) -> Vec<String> {
    split_lines(s).into_iter().map(|l| l.replace("\\n", "\n")).collect()
}

/// Położenie narzędzia T1 na stole (Orca `imex_tool_layout`): kolumna 0 po prawej (`*-right`),
/// rząd 0 z tyłu (`rear-*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub flip_x: bool,
    pub flip_y: bool,
}

/// Ustawienia IDEX/IQEX drukarki.
#[derive(Debug, Clone)]
pub struct Imex {
    pub gantry_count: usize,
    pub tools_per_gantry: usize,
    pub layout: Layout,
    pub clearance_x: f64,
    pub clearance_y: f64,
    pub margin: f64,
    pub firmware_managed: bool,
    pub names: Vec<String>,
    pub tools: Vec<String>,
    pub gcodes: Vec<String>,
}

/// Jeden tryb z tabeli trybów drukarki.
#[derive(Debug, Clone, PartialEq)]
pub struct Mode {
    pub name: String,
    pub index: usize,
    pub tools: String,
    pub gcode: String,
}

impl Imex {
    /// Ustawienia drukarki; `None`, gdy drukarka nie jest IDEX/IQEX (`is_imex`).
    pub fn from_config(cfg: &ResolvedConfig) -> Option<Imex> {
        let flag = |k: &str| cfg.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
        if !flag("is_imex") {
            return None;
        }
        let num = |k: &str, d: f64| cfg.get(k).and_then(|v| v.as_f64()).unwrap_or(d);
        let text = |k: &str| cfg.get(k).and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        let layout = text("imex_tool_layout");
        Some(Imex {
            gantry_count: (num("imex_gantry_count", 1.0).round() as usize).clamp(1, 2),
            tools_per_gantry: (num("imex_tools_per_gantry", 2.0).round() as usize).clamp(1, 4),
            layout: Layout { flip_x: layout.ends_with("right"), flip_y: layout.starts_with("rear") },
            clearance_x: num("imex_nozzle_clearance_x", 30.0).max(0.0),
            clearance_y: num("imex_nozzle_clearance_y", 30.0).max(0.0),
            margin: num("imex_carriage_margin", 0.0).max(0.0),
            firmware_managed: flag("imex_firmware_managed_zones"),
            names: split_lines(&text("imex_mode_names")),
            tools: split_lines(&text("imex_mode_active_tools")),
            gcodes: split_gcodes(&text("imex_mode_gcodes")),
        })
    }

    /// Tryb o nazwie `name` (pierwszy wiersz o tej nazwie); brakujące narzędzia i G-code
    /// krótszych list – puste (Orca `find_imex_mode`).
    pub fn find_mode(&self, name: &str) -> Option<Mode> {
        let index = self.names.iter().position(|n| n == name)?;
        Some(Mode {
            name: name.to_string(),
            index,
            tools: self.tools.get(index).cloned().unwrap_or_default(),
            gcode: self.gcodes.get(index).cloned().unwrap_or_default(),
        })
    }

    /// Tryb wybrany dla wydruku (`imex_parallel_mode`). Nieznany tryb albo tryb bez narzędzi
    /// – tryb główny z ostrzeżeniem (jak Orca `GCode::_do_export`).
    pub fn resolve(&self, requested: &str) -> Active {
        let requested = if requested.trim().is_empty() { PRIMARY } else { requested.trim() };
        let primary = || {
            self.find_mode(PRIMARY).unwrap_or(Mode {
                name: PRIMARY.into(),
                index: 0,
                tools: String::new(),
                gcode: String::new(),
            })
        };
        if requested == PRIMARY {
            return Active { mode: primary(), warning: None };
        }
        match self.find_mode(requested) {
            Some(m) if !m.tools.trim().is_empty() => Active { mode: m, warning: None },
            found => {
                let warning = if found.is_some() {
                    i18n::tr!(
                        "The IDEX/IQEX mode “{mode}” has no tools assigned on the selected printer – printing in primary mode instead. Assign the mode's tools in the printer settings (imex_mode_active_tools).",
                        mode = requested
                    )
                } else {
                    i18n::tr!(
                        "The IDEX/IQEX mode “{mode}” is not defined by the selected printer – printing in primary mode instead.",
                        mode = requested
                    )
                };
                Active { mode: primary(), warning: Some(warning) }
            }
        }
    }

    /// Narzędzie `idx` → (kolumna, rząd) na stole; kolumna/rząd 0 = min X / min Y.
    fn cell(&self, idx: usize) -> (usize, usize) {
        let (cols, rows) = (self.tools_per_gantry, self.gantry_count);
        let (c, r) = (idx % cols, idx / cols);
        (
            if self.layout.flip_x { cols - 1 - c } else { c },
            if self.layout.flip_y { rows.saturating_sub(1 + r) } else { r },
        )
    }
}

/// Tryb wydruku po rozwiązaniu.
#[derive(Debug, Clone)]
pub struct Active {
    pub mode: Mode,
    pub warning: Option<String>,
}

impl Active {
    /// Druk równoległy (kopia, lustro…): tryb inny niż główny.
    pub fn parallel(&self) -> bool {
        self.mode.name != PRIMARY
    }

    /// Fizyczne narzędzia trybu poza głównym (karetki pomocnicze, bez zmian narzędzia).
    pub fn secondaries(&self) -> Vec<(usize, Role)> {
        if !self.parallel() {
            return Vec::new();
        }
        let primary = primary_tool(&self.mode.tools);
        let mut seen = BTreeSet::new();
        parse_active_tools(&self.mode.tools)
            .into_iter()
            .filter(|(i, _)| Some(*i) != primary && seen.insert(*i))
            .collect()
    }
}

/// Prostokąt [x0, y0, x1, y1] w mm.
pub type Rect = [f64; 4];

/// Strefy stołu w trybie równoległym (Orca `ImexZoneLayout`).
#[derive(Debug, Clone, PartialEq)]
pub struct ZoneLayout {
    pub primary_head: usize,
    /// Środek strefy każdego aktywnego narzędzia (narzędzie `S` nie ma własnej strefy).
    pub head_centers: BTreeMap<usize, (f64, f64)>,
    /// Strefa głównego narzędzia – jedyne miejsce na modele.
    pub primary_zone: Rect,
    pub copy_zones: Vec<Rect>,
    pub mirror_zones: Vec<Rect>,
    /// Pasy kolizji karetek wewnątrz strefy głównej (tylko obok strefy lustra).
    pub collision_zones: Vec<Rect>,
    /// Informacyjne pasy marginesu przy pasach kolizji (`imex_carriage_margin`).
    pub margin_bands: Vec<Rect>,
    /// Kopie i odbicia do podglądu: narzędzie, rola i przekształcenie punktu.
    pub ghosts: Vec<Ghost>,
}

/// Kopia wydruku drukowana przez karetkę pomocniczą: x' = sx·x + dx, y' = sy·y + dy.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ghost {
    pub head: usize,
    pub role: Role,
    pub sx: f64,
    pub sy: f64,
    pub dx: f64,
    pub dy: f64,
}

impl Ghost {
    pub fn apply(&self, p: (f64, f64)) -> (f64, f64) {
        (self.sx * p.0 + self.dx, self.sy * p.1 + self.dy)
    }
}

/// Grupa narzędzi jednej suwnicy (Orca `group_imex_active_tools_by_gantry`).
struct Group {
    representative: usize,
    aggregate: bool,
}

fn group_by_gantry(tools: &[(usize, Role)], primary: usize, tpg: usize) -> BTreeMap<usize, Group> {
    let primary_gantry = primary / tpg;
    let primary_col = primary % tpg;
    let span = tools.iter().any(|(i, r)| i / tpg == primary_gantry && *r == Role::Span);
    let mut by: BTreeMap<usize, Vec<(usize, Role)>> = BTreeMap::new();
    for &(i, r) in tools {
        by.entry(i / tpg).or_default().push((i, r));
    }
    by.into_iter()
        .map(|(g, list)| {
            let paired = g * tpg + primary_col;
            let rep = list.iter().find(|(i, _)| *i == paired).or_else(|| list.iter().min_by_key(|(i, _)| *i)).copied();
            let (representative, role) = rep.unwrap_or((paired, Role::Copy));
            let same = list.iter().all(|(_, r)| *r == role);
            (g, Group { representative, aggregate: span && g != primary_gantry && list.len() >= 2 && same })
        })
        .collect()
}

/// Strefy stołu `bed` dla trybu o narzędziach `tools` (Orca `compute_imex_zone_layout`).
/// `None`, gdy tryb nie dzieli stołu (jedna karetka, siatka 1×1, brak głównego na siatce).
pub fn zone_layout(imex: &Imex, tools: &str, bed: Rect) -> Option<ZoneLayout> {
    let (cols, rows) = (imex.tools_per_gantry, imex.gantry_count);
    if cols * rows <= 1 {
        return None;
    }
    let primary = primary_tool(tools).filter(|p| *p < cols * rows)?;
    let parsed = parse_active_tools(tools);
    // Narzędzia z własną strefą: główne, kopie i lustra (S dzieli strefę głównego).
    let mut roles: BTreeMap<usize, Role> = BTreeMap::new();
    roles.insert(primary, Role::Primary);
    for &(i, r) in &parsed {
        if i >= cols * rows || i == primary {
            continue;
        }
        if matches!(r, Role::Copy | Role::Mirror) {
            roles.insert(i, r);
        }
    }
    let (pri_col, pri_row) = imex.cell(primary);
    let groups = group_by_gantry(&parsed, primary, cols);
    let mut copy_cells = BTreeSet::new();
    let mut mirror_cells = BTreeSet::new();
    for (&i, &r) in &roles {
        if r == Role::Primary {
            continue;
        }
        let cell = match groups.get(&(i / cols)) {
            Some(g) if g.aggregate => {
                if i != g.representative {
                    continue;
                }
                (pri_col, imex.cell(i).1)
            }
            _ => imex.cell(i),
        };
        if r == Role::Copy {
            copy_cells.insert(cell)
        } else {
            mirror_cells.insert(cell)
        };
    }
    let [x_min, y_min, x_max, y_max] = bed;
    // Strefy liczone z aktywnych kolumn i rzędów: nieaktywne narzędzie oddaje swoją część.
    let active_cols: Vec<usize> = roles.keys().map(|&i| imex.cell(i).0).collect::<BTreeSet<_>>().into_iter().collect();
    let active_rows: Vec<usize> = roles.keys().map(|&i| imex.cell(i).1).collect::<BTreeSet<_>>().into_iter().collect();
    let ck = |c: usize| active_cols.iter().position(|&x| x == c).unwrap_or(0);
    let rk = |r: usize| active_rows.iter().position(|&x| x == r).unwrap_or(0);
    let zone_w = (x_max - x_min) / active_cols.len().max(1) as f64;
    let zone_h = (y_max - y_min) / active_rows.len().max(1) as f64;
    let (pck, prk) = (ck(pri_col), rk(pri_row));
    let head_centers = roles
        .keys()
        .map(|&i| {
            let (c, r) = imex.cell(i);
            (i, (x_min + (ck(c) as f64 + 0.5) * zone_w, y_min + (rk(r) as f64 + 0.5) * zone_h))
        })
        .collect::<BTreeMap<_, _>>();
    let all: BTreeSet<(usize, usize)> = copy_cells.union(&mirror_cells).copied().collect();
    let row_sep = all.iter().any(|&(_, r)| r != pri_row);
    let col_sep = all.iter().any(|&(c, _)| c != pri_col);
    let boxes = |cells: &BTreeSet<(usize, usize)>| -> Vec<Rect> {
        if row_sep && !col_sep {
            let rows: BTreeSet<usize> = cells.iter().map(|&(_, r)| r).collect();
            rows.into_iter()
                .map(|r| {
                    let k = rk(r) as f64;
                    [x_min, y_min + k * zone_h, x_max, y_min + (k + 1.0) * zone_h]
                })
                .collect()
        } else if col_sep && !row_sep {
            let cs: BTreeSet<usize> = cells.iter().map(|&(c, _)| c).collect();
            cs.into_iter()
                .map(|c| {
                    let k = ck(c) as f64;
                    [x_min + k * zone_w, y_min, x_min + (k + 1.0) * zone_w, y_max]
                })
                .collect()
        } else {
            cells
                .iter()
                .map(|&(c, r)| {
                    let (a, b) = (ck(c) as f64, rk(r) as f64);
                    [x_min + a * zone_w, y_min + b * zone_h, x_min + (a + 1.0) * zone_w, y_min + (b + 1.0) * zone_h]
                })
                .collect()
        }
    };
    let copy_zones = boxes(&copy_cells);
    let mirror_zones = boxes(&mirror_cells);
    let pz = [
        if col_sep { x_min + pck as f64 * zone_w } else { x_min },
        if row_sep { y_min + prk as f64 * zone_h } else { y_min },
        if col_sep { x_min + (pck + 1) as f64 * zone_w } else { x_max },
        if row_sep { y_min + (prk + 1) as f64 * zone_h } else { y_max },
    ];
    // Pasy kolizji: tylko lustro (karetki jadą do siebie), sąsiednie w strefach i w tym samym
    // rzędzie / kolumnie co główne.
    let (mut right, mut left, mut top, mut bottom) = (false, false, false, false);
    for &(c, r) in &mirror_cells {
        let (zc, zr) = (ck(c), rk(r));
        if zr == prk && zc == pck + 1 {
            right = true;
        }
        if zr == prk && zc + 1 == pck {
            left = true;
        }
        if zr == prk + 1 && c == pri_col {
            top = true;
        }
        if zr + 1 == prk && c == pri_col {
            bottom = true;
        }
    }
    let (cw, chh, m) = (imex.clearance_x, imex.clearance_y, imex.margin);
    let (mut collision_zones, mut margin_bands) = (Vec::new(), Vec::new());
    if cw > 0.0 {
        if right {
            let b = x_min + (pck + 1) as f64 * zone_w;
            collision_zones.push([b - cw, pz[1], b, pz[3]]);
            if m > 0.0 {
                margin_bands.push([b - cw - m, pz[1], b - cw, pz[3]]);
            }
        }
        if left {
            let b = x_min + pck as f64 * zone_w;
            collision_zones.push([b, pz[1], b + cw, pz[3]]);
            if m > 0.0 {
                margin_bands.push([b + cw, pz[1], b + cw + m, pz[3]]);
            }
        }
    }
    if chh > 0.0 {
        if top {
            let b = y_min + (prk + 1) as f64 * zone_h;
            collision_zones.push([pz[0], b - chh, pz[2], b]);
            if m > 0.0 {
                margin_bands.push([pz[0], b - chh - m, pz[2], b - chh]);
            }
        }
        if bottom {
            let b = y_min + prk as f64 * zone_h;
            collision_zones.push([pz[0], b, pz[2], b + chh]);
            if m > 0.0 {
                margin_bands.push([pz[0], b + chh, pz[2], b + chh + m]);
            }
        }
    }
    // Kopie do podglądu (Orca `imex_head_transform`); X głowic zagregowanych – jak główne.
    let pc = head_centers[&primary];
    let ghosts = roles
        .iter()
        .filter(|(i, r)| **i != primary && matches!(r, Role::Copy | Role::Mirror))
        .filter_map(|(&i, &r)| {
            let aggregated = groups.get(&(i / cols)).is_some_and(|g| g.aggregate);
            if aggregated && groups.get(&(i / cols)).is_some_and(|g| g.representative != i) {
                return None;
            }
            let c = head_centers.get(&i)?;
            let off = (if aggregated { 0.0 } else { c.0 - pc.0 }, c.1 - pc.1);
            Some(match r {
                Role::Mirror if off.0.hypot(off.1) > 1e-9 => {
                    if i / cols == primary / cols {
                        Ghost { head: i, role: r, sx: -1.0, sy: 1.0, dx: 2.0 * pc.0 + off.0, dy: off.1 }
                    } else {
                        Ghost { head: i, role: r, sx: 1.0, sy: -1.0, dx: off.0, dy: 2.0 * pc.1 + off.1 }
                    }
                }
                _ => Ghost { head: i, role: r, sx: 1.0, sy: 1.0, dx: off.0, dy: off.1 },
            })
        })
        .collect();
    Some(ZoneLayout {
        primary_head: primary,
        head_centers,
        primary_zone: pz,
        copy_zones,
        mirror_zones,
        collision_zones,
        margin_bands,
        ghosts,
    })
}

/// Przesunięcie współrzędnych G-code, gdy strefy rozmieszcza firmware
/// (`imex_firmware_managed_zones`): środek strefy głównej trafia w (0, 0) (Orca
/// `compute_imex_slice_offset`).
pub fn slice_offset(imex: &Imex, layout: Option<&ZoneLayout>) -> (f64, f64) {
    match layout {
        Some(l) if imex.firmware_managed => {
            let z = l.primary_zone;
            ((z[0] + z[2]) / 2.0, (z[1] + z[3]) / 2.0)
        }
        _ => (0.0, 0.0),
    }
}

/// Czy prostokąt `b` nachodzi na strefę pomocniczą albo pas kolizji (Orca `imex_hull_violates`).
pub fn violates(layout: &ZoneLayout, b: Rect) -> bool {
    const EPS: f64 = 1e-3;
    let overlap = |z: &Rect| b[0] < z[2] - EPS && b[2] > z[0] + EPS && b[1] < z[3] - EPS && b[3] > z[1] + EPS;
    layout.copy_zones.iter().chain(&layout.mirror_zones).chain(&layout.collision_zones).any(overlap)
}

/// Powód, dla którego wydruku nie można drukować w trybie równoległym (Orca
/// `imex_multicolor_block_reason`, błąd cięcia w `Print::validate`); `used` – użyte filamenty
/// i ich fizyczne głowice. Głowice pomocnicze jadą za główną bez zmian narzędzia, więc:
/// - jeden filament musi drukować głowica główna trybu (Plyline – ostrzej niż Orca, która
///   wtedy bierze głowicę filamentu za główną);
/// - kilka filamentów: każdy na własnej głowicy (bez MMU na jednej głowicy), tryb z narzędziem
///   S na suwnicy głównej i filamenty tylko na głównej lub S.
pub fn block_reason(active: &Active, tools_per_gantry: usize, used: &[(usize, usize)]) -> Option<String> {
    if !active.parallel() {
        return None;
    }
    let mode = &active.mode.name;
    let tools = &active.mode.tools;
    let primary = primary_tool(tools)?;
    if let [(f, h)] = used {
        return (*h != primary).then(|| {
            i18n::tr!(
                "IDEX/IQEX mode “{mode}” prints with T{primary}, but filament {n} is routed to T{tool} (physical_extruder_map) – use a filament of T{primary} or change the mapping.",
                mode = mode,
                primary = primary,
                n = f + 1,
                tool = h
            )
        });
    }
    if used.len() <= 1 {
        return None;
    }
    let mut seen = BTreeSet::new();
    if used.iter().any(|(_, h)| !seen.insert(*h)) {
        return Some(i18n::tr!(
            "Multi-colour printing in the IDEX/IQEX mode “{mode}” needs a separate toolhead for every filament – two of the filaments are routed to the same toolhead (physical_extruder_map), which the other carriages cannot follow.",
            mode = mode
        ));
    }
    let tpg = tools_per_gantry.max(1);
    let parsed = parse_active_tools(tools);
    let gantries: BTreeSet<usize> = parsed.iter().map(|(i, _)| i / tpg).collect();
    if gantries.len() < 2 {
        return Some(i18n::tr!(
            "Multi-colour printing in the IDEX/IQEX mode “{mode}” is not possible – all of its tools sit on one gantry. Use the primary mode for multi-colour prints.",
            mode = mode
        ));
    }
    let mut heads: BTreeSet<usize> = BTreeSet::from([primary]);
    heads.extend(parsed.iter().filter(|(i, r)| i / tpg == primary / tpg && *r == Role::Span).map(|(i, _)| *i));
    if heads.len() < 2 {
        return Some(i18n::tr!(
            "Multi-colour printing in the IDEX/IQEX mode “{mode}” needs a span tool (S) on the primary gantry – use one filament or the primary mode.",
            mode = mode
        ));
    }
    let list = heads.iter().map(|h| format!("T{h}")).collect::<Vec<_>>().join("/");
    used.iter().find(|(_, h)| !heads.contains(h)).map(|(_, h)| {
        i18n::tr!(
            "In the IDEX/IQEX mode “{mode}” colours are printed only by {tools}, but a filament is routed to T{tool}.",
            mode = mode,
            tools = list,
            tool = h
        )
    })
}

/// Fizyczna głowica filamentu `e` (`physical_extruder_map`, -1 = ten sam numer).
pub fn physical_head(cfg: &ResolvedConfig, e: usize) -> usize {
    match cfg.get_for("physical_extruder_map", e).and_then(|r| r.value.as_f64()) {
        Some(v) if v >= 0.0 => v.round() as usize,
        _ => e,
    }
}

/// Filament drukowany głowicą `head`: pierwszy filament przypisany tej głowicy z wybranym
/// presetem filamentu, inaczej `fallback` (ten sam filament we wszystkich głowicach – zwykły
/// wydruk kopii; Orca czyta wtedy wartość filamentu 0).
pub fn filament_for_head(cfg: &ResolvedConfig, head: usize, fallback: usize) -> usize {
    let has_filament = |e: usize| {
        cfg.get_for("filament_type", e).is_some_and(|r| matches!(r.source.layer, config::Layer::Filament(_)))
    };
    (0..cfg.extruders.max(1)).find(|&e| physical_head(cfg, e) == head && has_filament(e)).unwrap_or(fallback)
}

/// Pierwszy filament prowadzony do głowicy `head` (Orca `first_filament_for_physical_head`);
/// bez takiego filamentu – numer głowicy (tablica `is_extruder_used` ma pozycje na głowice).
pub fn first_filament_for_head(cfg: &ResolvedConfig, head: usize) -> usize {
    (0..cfg.extruders.max(head + 1)).find(|&e| physical_head(cfg, e) == head).unwrap_or(head)
}

/// Zmienne szablonów Orca: `imex_mode`, `imex_mode_index`, `imex_mode_gcode` i listy trybów.
pub fn template_vars(imex: Option<&Imex>, active: Option<&Active>) -> Vec<(&'static str, Value)> {
    let strings = |v: &[String]| Value::List(v.iter().map(|s| Value::Str(s.clone())).collect());
    let (mode, index, gcode) = match active {
        Some(a) => (a.mode.name.clone(), a.mode.index as i64, a.mode.gcode.clone()),
        None => (String::new(), 0, String::new()),
    };
    let mut v = vec![
        ("imex_mode", Value::Str(mode)),
        ("imex_mode_index", Value::Int(index)),
        ("imex_mode_gcode", Value::Str(gcode)),
    ];
    if let Some(i) = imex {
        v.push(("imex_mode_names", strings(&i.names)));
        v.push(("imex_mode_active_tools", strings(&i.tools)));
        v.push(("imex_mode_gcodes", strings(&i.gcodes)));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idex() -> Imex {
        Imex {
            gantry_count: 1,
            tools_per_gantry: 2,
            layout: Layout { flip_x: false, flip_y: false },
            clearance_x: 40.0,
            clearance_y: 30.0,
            margin: 0.0,
            firmware_managed: false,
            names: vec!["primary".into(), "copy".into(), "mirror".into()],
            tools: vec!["0:P".into(), "0:P,1:C".into(), "0:P,1:M".into()],
            gcodes: vec!["SET_PRINT_MODE MODE=PRIMARY".into(), "SET_PRINT_MODE MODE=COPY".into(), "M605 S3".into()],
        }
    }

    #[test]
    fn parses_tools_like_orca() {
        assert_eq!(
            parse_active_tools("0:P, 1:C,2:M,3:S"),
            vec![(0, Role::Primary), (1, Role::Copy), (2, Role::Mirror), (3, Role::Span)]
        );
        // Bez roli – kopia; nieznana rola – kopia; śmieci pominięte.
        assert_eq!(parse_active_tools("1,2:X,abc,"), vec![(1, Role::Copy), (2, Role::Copy)]);
        assert_eq!(primary_tool("1:C,3:P"), Some(3));
        assert_eq!(primary_tool("2,0:C"), Some(2));
        assert_eq!(primary_tool("1:C"), None);
        assert_eq!(split_gcodes("A\\nB\nC\n"), vec!["A\nB".to_string(), "C".into()]);
    }

    #[test]
    fn unknown_or_empty_mode_falls_back_to_primary() {
        let i = idex();
        let a = i.resolve("copy");
        assert!(a.parallel() && a.warning.is_none());
        assert_eq!((a.mode.index, a.mode.gcode.as_str()), (1, "SET_PRINT_MODE MODE=COPY"));
        assert_eq!(a.secondaries(), vec![(1, Role::Copy)]);
        let a = i.resolve("dup");
        assert!(!a.parallel() && a.warning.is_some());
        assert_eq!(a.mode.gcode, "SET_PRINT_MODE MODE=PRIMARY");
        let mut short = idex();
        short.tools.truncate(2);
        let a = short.resolve("mirror");
        assert!(!a.parallel() && a.warning.is_some());
    }

    #[test]
    fn idex_copy_halves_the_bed_without_collision_strip() {
        let l = zone_layout(&idex(), "0:P,1:C", [0.0, 0.0, 400.0, 300.0]).unwrap();
        assert_eq!(l.primary_zone, [0.0, 0.0, 200.0, 300.0]);
        assert_eq!(l.copy_zones, vec![[200.0, 0.0, 400.0, 300.0]]);
        assert!(l.mirror_zones.is_empty() && l.collision_zones.is_empty());
        let g = l.ghosts[0];
        assert_eq!(g.apply((50.0, 10.0)), (250.0, 10.0));
        assert!(violates(&l, [150.0, 0.0, 210.0, 50.0]));
        assert!(!violates(&l, [10.0, 0.0, 199.0, 50.0]));
    }

    #[test]
    fn idex_mirror_adds_collision_strip_and_mirrors_about_bed_center() {
        let l = zone_layout(&idex(), "0:P,1:M", [0.0, 0.0, 400.0, 300.0]).unwrap();
        assert_eq!(l.mirror_zones, vec![[200.0, 0.0, 400.0, 300.0]]);
        assert_eq!(l.collision_zones, vec![[160.0, 0.0, 200.0, 300.0]]);
        let g = l.ghosts[0];
        assert_eq!(g.apply((50.0, 10.0)), (350.0, 10.0));
        assert!(violates(&l, [100.0, 0.0, 170.0, 50.0]));
        assert!(!violates(&l, [100.0, 0.0, 159.0, 50.0]));
    }

    #[test]
    fn tool_layout_right_puts_primary_on_the_right() {
        let mut i = idex();
        i.layout.flip_x = true;
        let l = zone_layout(&i, "0:P,1:M", [0.0, 0.0, 400.0, 300.0]).unwrap();
        assert_eq!(l.primary_zone, [200.0, 0.0, 400.0, 300.0]);
        assert_eq!(l.collision_zones, vec![[200.0, 0.0, 240.0, 300.0]]);
    }

    #[test]
    fn dual_gantry_splits_rows_and_iqex_quadrants() {
        let mut dg = idex();
        dg.tools_per_gantry = 1;
        dg.gantry_count = 2;
        dg.layout.flip_y = true;
        let l = zone_layout(&dg, "0:P,1:M", [0.0, 0.0, 400.0, 340.0]).unwrap();
        // T1 z tyłu: strefa główna – tylna połowa, pas kolizji wzdłuż jej przedniej krawędzi.
        assert_eq!(l.primary_zone, [0.0, 170.0, 400.0, 340.0]);
        assert_eq!(l.collision_zones, vec![[0.0, 170.0, 400.0, 200.0]]);
        assert_eq!(l.ghosts[0].apply((10.0, 300.0)), (10.0, 40.0));

        let mut iq = idex();
        iq.gantry_count = 2;
        iq.layout.flip_y = true;
        let l = zone_layout(&iq, "0:P,1:C,2:C,3:C", [0.0, 0.0, 400.0, 340.0]).unwrap();
        assert_eq!(l.primary_zone, [0.0, 170.0, 200.0, 340.0]);
        assert_eq!(l.copy_zones.len(), 3);
        assert_eq!(l.ghosts.len(), 3);
        // Tryb wielokolorowy: S na suwnicy głównego dzieli jego strefę; druga suwnica – pas całej szerokości.
        let l = zone_layout(&iq, "0:P,1:S,2:M,3:M", [0.0, 0.0, 400.0, 340.0]).unwrap();
        assert_eq!(l.primary_zone, [0.0, 170.0, 400.0, 340.0]);
        assert_eq!(l.mirror_zones, vec![[0.0, 0.0, 400.0, 170.0]]);
        assert_eq!(l.ghosts.len(), 1);
    }

    #[test]
    fn firmware_managed_zones_center_the_primary_zone() {
        let mut i = idex();
        i.firmware_managed = true;
        let l = zone_layout(&i, "0:P,1:C", [0.0, 0.0, 400.0, 300.0]);
        assert_eq!(slice_offset(&i, l.as_ref()), (100.0, 150.0));
        assert_eq!(slice_offset(&i, None), (0.0, 0.0));
    }

    #[test]
    fn parallel_modes_restrict_filaments_to_primary_and_span_heads() {
        let i = idex();
        let a = i.resolve("copy");
        assert!(block_reason(&a, 2, &[(0, 0)]).is_none());
        // Jeden filament na głowicy innej niż główna trybu.
        assert!(block_reason(&a, 2, &[(0, 1)]).is_some());
        assert!(block_reason(&a, 2, &[(0, 0), (1, 1)]).is_some());
        assert!(block_reason(&i.resolve("primary"), 2, &[(0, 0), (1, 1)]).is_none());
        let mut iq = idex();
        iq.gantry_count = 2;
        iq.names.push("mc".into());
        iq.tools.push("0:P,1:S,2:C,3:C".into());
        let a = iq.resolve("mc");
        assert!(block_reason(&a, 2, &[(0, 0), (1, 1)]).is_none());
        assert!(block_reason(&a, 2, &[(0, 0), (1, 2)]).is_some());
        // Dwa filamenty na jednej głowicy (MMU).
        assert!(block_reason(&a, 2, &[(0, 0), (1, 0)]).is_some());
    }
}
