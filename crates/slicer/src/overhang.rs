// SPDX-License-Identifier: AGPL-3.0-or-later
//! Nawisy ścian: stopień nawisu każdego odcinka (zwalnianie), odwracanie kierunku ścian
//! z nawisem na parzystych warstwach, dodatkowe obwody nad nawisami i „nawisy drukowalne”
//! (stożki pod nawisami jak `make_overhang_printable` w OrcaSlicerze).

use crate::params::{ScarfKind, WallFeatures, spacing};
use crate::regions::IslandWalls;
use crate::slice::LayerSpec;
use crate::toolpath::{ExtrusionPath, PointAttr, Role};
use core_geom::clip::{self, Join};
use core_geom::{BoundingBox2, ExPolygon, Point, Polygon, Polyline, scaled};

/// Granice stopni nawisu: ułamek szerokości linii poza krawędzią warstwy poniżej.
/// Stopień 0: < 10%, 1: 10–25%, 2: 25–50%, 3: 50–75%, 4: 75–100%, 5: cała linia w powietrzu.
const LEVELS: [f64; 5] = [0.10, 0.25, 0.50, 0.75, 1.0];

/// Najniższy stopień nawisu, przy którym oś linii wisi w powietrzu (ponad połowa szerokości poza
/// podparciem): szew i wycieranie omijają takie odcinki, z nich składają się krótkie nawisy-mosty.
pub const HANGING: u8 = 3;

/// Obszary warstwy poniżej poszerzone dla jednej szerokości linii: `regions[k]` zawiera osie
/// linii, których niepodparta część nie przekracza `LEVELS[k]` szerokości.
struct LevelRegions {
    width: f64,
    regions: Vec<Vec<ExPolygon>>,
}

/// Obszary stopni nawisu warstwy (liczone raz dla każdej szerokości linii).
pub struct OverhangMap<'a> {
    below: &'a [ExPolygon],
    cache: Vec<LevelRegions>,
}

impl<'a> OverhangMap<'a> {
    pub fn new(below: &'a [ExPolygon]) -> Self {
        OverhangMap { below, cache: Vec::new() }
    }

    fn regions(&mut self, width: f64) -> &[Vec<ExPolygon>] {
        let i = match self.cache.iter().position(|c| (c.width - width).abs() < 1e-6) {
            Some(i) => i,
            None => {
                let regions = LEVELS
                    .iter()
                    .map(|f| clip::offset(self.below, scaled(f * width - width / 2.0), Join::Miter))
                    .collect();
                self.cache.push(LevelRegions { width, regions });
                self.cache.len() - 1
            }
        };
        &self.cache[i].regions
    }

    /// Stopień nawisu punktu osi linii o szerokości `width`.
    fn level_at(&mut self, p: Point, width: f64) -> u8 {
        let regions = self.regions(width);
        regions.iter().position(|r| r.iter().any(|e| e.contains(p))).unwrap_or(LEVELS.len()) as u8
    }

    /// Czy linia (oś) wychodzi poza krawędź warstwy poniżej o co najmniej `amount` mm
    /// (niepodparta część linii o szerokości `width`).
    pub fn sticks_out(&self, line: &Polyline, width: f64, amount: f64) -> bool {
        let region = clip::offset(self.below, scaled(amount - width / 2.0), Join::Miter);
        let inside: f64 = clip::clip_polylines(std::slice::from_ref(line), &region).iter().map(|l| l.length_mm()).sum();
        line.length_mm() - inside > 0.01
    }
}

/// Polilinia otwarta z punktami ścieżki (dla zamkniętej – z powrotem do początku),
/// atrybutami i szerokościami odcinków.
fn open_points(path: &ExtrusionPath) -> (Vec<Point>, Vec<PointAttr>, Vec<f64>) {
    let mut pts = path.points.clone();
    let mut attrs = path.attrs.clone();
    let mut widths = path.widths.clone();
    if path.closed && pts.len() > 1 {
        pts.push(pts[0]);
        if !attrs.is_empty() {
            attrs.push(attrs[0]);
        }
        if !widths.is_empty() {
            widths.push(widths[0]);
        }
    }
    (pts, attrs, widths)
}

/// Długości narastające wzdłuż polilinii [jednostki całkowite].
fn cumulative(pts: &[Point]) -> Vec<f64> {
    let mut acc = vec![0.0; pts.len()];
    for i in 1..pts.len() {
        acc[i] = acc[i - 1] + pts[i - 1].distance_to(pts[i]);
    }
    acc
}

/// Położenie (długość od początku) punktu `q` leżącego na polilinii.
fn locate(pts: &[Point], cum: &[f64], q: Point) -> f64 {
    let mut best = (f64::MAX, 0.0);
    for i in 1..pts.len() {
        let (a, b) = (pts[i - 1], pts[i]);
        let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
        let len2 = dx * dx + dy * dy;
        let t =
            if len2 > 0.0 { (((q.x - a.x) as f64 * dx + (q.y - a.y) as f64 * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
        let (px, py) = (a.x as f64 + dx * t, a.y as f64 + dy * t);
        let d = (px - q.x as f64).hypot(py - q.y as f64);
        if d < best.0 {
            best = (d, cum[i - 1] + t * len2.sqrt());
        }
    }
    best.1
}

/// Punkt i atrybut na długości `s` polilinii (interpolacja liniowa); indeks odcinka.
fn point_at(pts: &[Point], attrs: &[PointAttr], cum: &[f64], s: f64) -> (Point, Option<PointAttr>, usize) {
    let i = cum.partition_point(|&c| c < s).clamp(1, pts.len() - 1);
    let (a, b) = (pts[i - 1], pts[i]);
    let len = cum[i] - cum[i - 1];
    let t = if len > 0.0 { ((s - cum[i - 1]) / len).clamp(0.0, 1.0) } else { 0.0 };
    let p = Point::new(a.x + ((b.x - a.x) as f64 * t).round() as i64, a.y + ((b.y - a.y) as f64 * t).round() as i64);
    let attr = (!attrs.is_empty()).then(|| PointAttr {
        dz: attrs[i - 1].dz + (attrs[i].dz - attrs[i - 1].dz) * t,
        // Odcinek przecięty w środku zachowuje przepływ.
        flow: attrs[i].flow,
    });
    (p, attr, i)
}

/// Fragment polilinii od długości `a` do `b` (z punktami pośrednimi): punkty, atrybuty
/// i szerokości odcinków (puste, gdy `widths` puste).
fn sub_path(
    pts: &[Point],
    attrs: &[PointAttr],
    widths: &[f64],
    cum: &[f64],
    a: f64,
    b: f64,
) -> (Vec<Point>, Vec<PointAttr>, Vec<f64>) {
    let (p0, a0, i0) = point_at(pts, attrs, cum, a);
    let mut out = vec![p0];
    let mut out_a: Vec<PointAttr> = a0.into_iter().collect();
    let mut out_w: Vec<f64> = widths.get(i0).copied().into_iter().collect();
    for i in 0..pts.len() {
        if cum[i] > a + 1.0 && cum[i] < b - 1.0 {
            out.push(pts[i]);
            if !attrs.is_empty() {
                out_a.push(attrs[i]);
            }
            if !widths.is_empty() {
                out_w.push(widths[i]);
            }
        }
    }
    let (p1, a1, i1) = point_at(pts, attrs, cum, b);
    out.push(p1);
    out_a.extend(a1);
    out_w.extend(widths.get(i1).copied());
    (out, out_a, out_w)
}

/// Dzieli ścieżki ścian na odcinki o jednakowym stopniu nawisu (pole `overhang`).
/// Ścieżka zamknięta staje się ciągiem otwartych fragmentów (bez przejazdów między nimi).
/// Otwarte ściany zewnętrzne bez atrybutów (cienkie ściany) zostają bez zmian.
pub fn split_by_overhang(paths: Vec<ExtrusionPath>, map: &mut OverhangMap) -> Vec<ExtrusionPath> {
    let mut out = Vec::with_capacity(paths.len());
    for path in paths {
        // Cienkie ściany (otwarte linie zewnętrzne o zmiennej szerokości, często szersze niż
        // podparcie) pomijamy – stopień nawisu linii węższej niż jej szerokość nic nie mówi.
        let thin_wall = path.role == Role::OuterWall && !path.closed && path.attrs.is_empty();
        if !matches!(path.role, Role::OuterWall | Role::InnerWall) || path.points.len() < 2 || thin_wall {
            out.push(path);
            continue;
        }
        match split_one(&path, map) {
            Some(parts) => out.extend(parts),
            None => out.push(path),
        }
    }
    out
}

/// Kolejna część podzielonej ścieżki: zaczyna się tam, gdzie kończy poprzednia (bez przejazdu).
fn continuation(part: &mut ExtrusionPath) {
    part.travel_via.clear();
    part.travel_inside = false;
    part.retract = false;
    part.hop = false;
}

fn split_one(path: &ExtrusionPath, map: &mut OverhangMap) -> Option<Vec<ExtrusionPath>> {
    let (pts, attrs, widths) = open_points(path);
    let line = Polyline::new(pts.clone());
    let total = line.length_mm();
    if total < 1e-3 {
        return None;
    }
    let width = path.width;
    let regions = map.regions(width).to_vec();
    // Szybko: cała linia w obszarze bez nawisu.
    let supported: f64 =
        clip::clip_polylines(std::slice::from_ref(&line), &regions[0]).iter().map(|l| l.length_mm()).sum();
    if total - supported < 1e-3 {
        return None;
    }
    let cum = cumulative(&pts);
    let end = *cum.last().unwrap();
    // Miejsca podziału: końce kawałków linii w każdym obszarze.
    let mut cuts = vec![0.0, end];
    for r in &regions {
        for piece in clip::clip_polylines(std::slice::from_ref(&line), r) {
            for q in [piece.points[0], *piece.points.last().unwrap()] {
                cuts.push(locate(&pts, &cum, q));
            }
        }
    }
    cuts.sort_by(f64::total_cmp);
    // Pomijamy kawałki krótsze niż 1/5 szerokości linii (szum na granicy obszarów).
    let min_len = scaled(width * 0.2) as f64;
    cuts.dedup_by(|b, a| *b - *a < min_len);
    if let Some(l) = cuts.last_mut() {
        *l = end;
    }
    if cuts.len() < 2 {
        return None;
    }
    // Stopień każdego przedziału (w środku), sąsiednie o tym samym stopniu łączone.
    let mut spans: Vec<(f64, f64, u8)> = Vec::new();
    for w in cuts.windows(2) {
        let (a, b) = (w[0], w[1]);
        if b - a < 1.0 {
            continue;
        }
        let (mid, _, _) = point_at(&pts, &attrs, &cum, (a + b) / 2.0);
        let lvl = map.level_at(mid, width);
        match spans.last_mut() {
            Some(last) if last.2 == lvl => last.1 = b,
            _ => spans.push((a, b, lvl)),
        }
    }
    if spans.iter().all(|s| s.2 == 0) {
        return None;
    }
    let mut parts = Vec::with_capacity(spans.len());
    for (k, (a, b, lvl)) in spans.into_iter().enumerate() {
        let (p, at, ws) = sub_path(&pts, &attrs, &widths, &cum, a, b);
        let mut part = ExtrusionPath { points: p, attrs: at, widths: ws, closed: false, overhang: lvl, ..path.clone() };
        if k > 0 {
            continuation(&mut part);
        }
        parts.push(part);
    }
    Some(parts)
}

/// Odwraca kierunek zamkniętych pętli ścian z nawisem większym niż `threshold` szerokości linii
/// (0 = wszystkie ściany). Początek (szew) zostaje na miejscu.
pub fn reverse_overhanging(paths: &mut [ExtrusionPath], map: &OverhangMap, threshold: f64) {
    for path in paths.iter_mut() {
        if !path.closed || !matches!(path.role, Role::OuterWall | Role::InnerWall) || path.points.len() < 3 {
            continue;
        }
        let reverse = threshold <= 0.0 || {
            let (pts, _, _) = open_points(path);
            map.sticks_out(&Polyline::new(pts), path.width, threshold * path.width)
        };
        if reverse {
            path.points[1..].reverse();
            if !path.attrs.is_empty() {
                path.attrs[1..].reverse();
            }
            if path.widths.len() == path.points.len() {
                // Odcinek kończący się w punkcie: p₀→p₁ staje się zamykającym, pᵢ→pᵢ₊₁ kończy
                // się teraz w pᵢ.
                path.widths.rotate_left(1);
                path.widths[1..].reverse();
            }
        }
    }
}

/// Obróbka ścian warstwy po ustaleniu kolejności i szwu: odwracanie na parzystych warstwach,
/// szew szalowy, podział według stopnia nawisu, krótkie nawisy jako mosty. `below` – kontury
/// warstwy poniżej; `features[g]` – funkcje ścian grupy obiektów `g` na tej warstwie (pole
/// `group` ścieżki).
pub fn post_process_walls(
    paths: Vec<ExtrusionPath>,
    below: &[ExPolygon],
    layer: usize,
    height: f64,
    features: &[&WallFeatures],
) -> Vec<ExtrusionPath> {
    // Podział według stopnia nawisu potrzebny do prędkości nawisów, krótkich mostów
    // i szacowania podwiniętych krawędzi.
    let split = |f: &WallFeatures| f.overhang_speed.is_some() || f.short_bridge.is_some() || f.curled_slowdown;
    let active = |f: &WallFeatures| f.scarf.is_some() || f.overhang_reverse.is_some() || split(f);
    if layer == 0 || !features.iter().any(|f| active(f)) {
        return paths;
    }
    // Fuzzy skin przesuwa punkty ściany na zewnątrz – podparcie poszerzone o jego grubość,
    // inaczej każdy wypchnięty punkt liczyłby się jako nawis.
    let grown: Vec<Option<Vec<ExPolygon>>> = features
        .iter()
        .map(|f| {
            f.fuzzy
                .filter(|z| z.thickness > 0.0 && active(f))
                .map(|z| clip::offset(below, scaled(z.thickness), Join::Miter))
        })
        .collect();
    let mut maps: Vec<OverhangMap> = grown.iter().map(|g| OverhangMap::new(g.as_deref().unwrap_or(below))).collect();
    let mut out = Vec::with_capacity(paths.len());
    for mut path in paths {
        let g = path.group;
        let Some(f) = features.get(g).filter(|f| active(f)) else {
            out.push(path);
            continue;
        };
        let map = &mut maps[g];
        // Kontur czy otwór – z orientacji przed ewentualnym odwróceniem (kontury CCW).
        // Liczone tylko przy szwie scarf (kopia punktów dla każdej ścieżki niepotrzebna).
        let is_contour = f.scarf.is_some() && (!path.closed || Polygon::new(path.points.clone()).is_ccw());
        if let Some(t) = f.overhang_reverse
            && layer % 2 == 1
        {
            reverse_overhanging(std::slice::from_mut(&mut path), map, t);
        }
        if let Some(sc) = f.scarf {
            let wall = path.role == Role::OuterWall || (sc.inner_walls && path.role == Role::InnerWall);
            if wall && path.closed && (sc.kind == ScarfKind::All || is_contour) {
                crate::scarf::apply(&mut path, height, &sc);
            }
        }
        if !split(f) {
            out.push(path);
            continue;
        }
        let first = out.len();
        let closed = path.closed;
        out.extend(split_by_overhang(vec![path], map));
        let parts = &mut out[first..];
        if let Some((max_len, _)) = f.short_bridge {
            mark_short_bridges(parts, closed, max_len);
        }
        for q in parts.iter_mut() {
            if !matches!(q.role, Role::OuterWall | Role::InnerWall) {
                continue;
            }
            if q.bridge {
                q.overhang_speed = f.short_bridge.map(|b| b.1);
            } else if let Some(levels) = f.overhang_speed
                && q.overhang > 0
            {
                q.overhang_speed = Some(levels[(q.overhang as usize - 1).min(4)]);
            }
        }
    }
    out
}

/// Krótkie nawisy jako mosty: w częściach jednej podzielonej ściany (`parts`, kolejno, ściana
/// pierwotnie zamknięta, gdy `closed`) ciągi części wiszących w powietrzu ([`HANGING`]) o długości
/// do `max_len` mm, z odcinkiem prawie całkiem w powietrzu (stopień ≥ 4) i zaczepione o podpartą
/// część ściany z jednej albo obu stron, dostają `bridge` (przepływ, prędkość i wentylator mostu).
pub fn mark_short_bridges(parts: &mut [ExtrusionPath], closed: bool, max_len: f64) {
    let n = parts.len();
    let hanging: Vec<bool> =
        parts.iter().map(|p| matches!(p.role, Role::OuterWall | Role::InnerWall) && p.overhang >= HANGING).collect();
    if n == 0 || hanging.iter().all(|h| *h) || !hanging.iter().any(|h| *h) {
        // Bez nawisu albo cała ściana w powietrzu (nie ma o co zaczepić).
        return;
    }
    // Ciągi części wiszących: (początek, liczba części); w pętli ciąg może przechodzić przez szew.
    let mut runs: Vec<Vec<usize>> = Vec::new();
    let mut i = 0;
    while i < n {
        if !hanging[i] {
            i += 1;
            continue;
        }
        let mut run = Vec::new();
        while i < n && hanging[i] {
            run.push(i);
            i += 1;
        }
        runs.push(run);
    }
    if closed && runs.len() > 1 && hanging[0] && hanging[n - 1] {
        let head = runs.remove(0);
        runs.last_mut().unwrap().extend(head);
    }
    for run in runs {
        let len: f64 = run.iter().map(|&k| parts[k].length_mm()).sum();
        let top = run.iter().map(|&k| parts[k].overhang).max().unwrap_or(0);
        if len <= max_len && top >= 4 {
            for k in run {
                parts[k].bridge = true;
            }
        }
    }
}

/// Czy pętle ściany zewnętrznej (osie linii o szerokości `width`) wiszą nad powietrzem na
/// długości co najmniej jednej szerokości linii (oś poza konturem warstwy poniżej).
pub fn outer_wall_hangs(loops: &[Polyline], below: &[ExPolygon], width: f64) -> bool {
    if below.is_empty() {
        return false;
    }
    let total: f64 = loops.iter().map(Polyline::length_mm).sum();
    let inside: f64 = clip::clip_polylines(loops, below).iter().map(Polyline::length_mm).sum();
    total - inside >= width
}

/// Szacowane podwinięcia krawędzi nawisów warstwy (uproszczony estymator PrusaSlicera): ciągi
/// sąsiednich odcinków ścian wiszących w powietrzu, z odcinkiem prawie całkiem w powietrzu
/// (stopień ≥ 4) i dłuższe niż dwie szerokości linii, podwijają się na końcach i wzdłuż swobodnej
/// krawędzi. Wynik: pas szerokości linii wokół takich ciągów.
pub fn curled_spots(paths: &[ExtrusionPath]) -> Vec<ExPolygon> {
    struct Run {
        lines: Vec<Polyline>,
        len: f64,
        top: u8,
        width: f64,
    }
    fn flush(run: &mut Run, lines: &mut Vec<Polyline>, width: &mut f64) {
        if run.top >= 4 && run.len >= 2.0 * run.width {
            lines.append(&mut run.lines);
            *width = width.max(run.width);
        }
        *run = Run { lines: Vec::new(), len: 0.0, top: 0, width: 0.0 };
    }
    let mut lines = Vec::new();
    let mut width: f64 = 0.0;
    let mut run = Run { lines: Vec::new(), len: 0.0, top: 0, width: 0.0 };
    let mut prev_end: Option<Point> = None;
    for p in paths {
        let hanging =
            matches!(p.role, Role::OuterWall | Role::InnerWall) && p.overhang >= HANGING && p.points.len() >= 2;
        let continues = hanging && !run.lines.is_empty() && prev_end == Some(p.first());
        if !continues {
            flush(&mut run, &mut lines, &mut width);
        }
        if hanging {
            run.lines.push(Polyline::new(open_points(p).0));
            run.len += p.length_mm();
            run.top = run.top.max(p.overhang);
            run.width = run.width.max(p.width);
        }
        prev_end = p.points.first().map(|_| p.end());
    }
    flush(&mut run, &mut lines, &mut width);
    clip::offset_polylines(&lines, scaled(width))
}

/// Zwalnianie nad podwiniętymi krawędziami (`curled` – pas z [`curled_spots`] warstwy poniżej):
/// ściany dzielone na granicy pasa, części nad nim dostają `curled`; przejazd, który przecina pas,
/// dostaje `hop` (podniesienie dyszy). `from` – położenie dyszy przed warstwą (koniec poprzedniej).
pub fn slow_down_over_curled(
    paths: Vec<ExtrusionPath>,
    curled: &[ExPolygon],
    from: Option<Point>,
) -> Vec<ExtrusionPath> {
    if curled.is_empty() {
        return paths;
    }
    // Obrys pasa: szybkie pominięcie ścieżek i przejazdów daleko od niego.
    let Some(bb) = BoundingBox2::from_points(curled.iter().flat_map(|e| e.contour.points.iter().copied())) else {
        return paths;
    };
    let near = |pts: &[Point]| {
        BoundingBox2::from_points(pts.iter().copied())
            .is_some_and(|b| b.min.x <= bb.max.x && b.max.x >= bb.min.x && b.min.y <= bb.max.y && b.max.y >= bb.min.y)
    };
    let mut out = Vec::with_capacity(paths.len());
    let mut pos = from;
    for mut path in paths {
        if path.points.is_empty() {
            out.push(path);
            continue;
        }
        if let Some(a) = pos
            && a != path.first()
        {
            let route: Vec<Point> =
                std::iter::once(a).chain(path.travel_via.iter().copied()).chain([path.first()]).collect();
            if near(&route) {
                let over: f64 =
                    clip::clip_polylines(&[Polyline::new(route)], curled).iter().map(Polyline::length_mm).sum();
                path.hop = over > 0.2;
            }
        }
        pos = Some(path.end());
        if matches!(path.role, Role::OuterWall | Role::InnerWall) && path.points.len() >= 2 && near(&path.points) {
            match split_by_region(&path, curled) {
                Some(parts) => out.extend(parts),
                None => out.push(path),
            }
        } else {
            out.push(path);
        }
    }
    out
}

/// Dzieli ścieżkę na części w obszarze `region` (`curled = true`) i poza nim; `None`, gdy
/// ścieżka nie wchodzi w obszar.
fn split_by_region(path: &ExtrusionPath, region: &[ExPolygon]) -> Option<Vec<ExtrusionPath>> {
    let (pts, attrs, widths) = open_points(path);
    let line = Polyline::new(pts.clone());
    let pieces = clip::clip_polylines(std::slice::from_ref(&line), region);
    let inside: f64 = pieces.iter().map(Polyline::length_mm).sum();
    if inside < 1e-3 {
        return None;
    }
    let cum = cumulative(&pts);
    let end = *cum.last().unwrap();
    if line.length_mm() - inside < 1e-3 {
        let mut whole = path.clone();
        whole.curled = true;
        return Some(vec![whole]);
    }
    let mut cuts = vec![0.0, end];
    for piece in &pieces {
        for q in [piece.points[0], *piece.points.last().unwrap()] {
            cuts.push(locate(&pts, &cum, q));
        }
    }
    cuts.sort_by(f64::total_cmp);
    let min_len = scaled(path.width * 0.5) as f64;
    cuts.dedup_by(|b, a| *b - *a < min_len);
    if let Some(l) = cuts.last_mut() {
        *l = end;
    }
    let mut spans: Vec<(f64, f64, bool)> = Vec::new();
    for w in cuts.windows(2) {
        let (a, b) = (w[0], w[1]);
        if b - a < 1.0 {
            continue;
        }
        let (mid, _, _) = point_at(&pts, &attrs, &cum, (a + b) / 2.0);
        let inside = region.iter().any(|e| e.contains(mid));
        match spans.last_mut() {
            Some(last) if last.2 == inside => last.1 = b,
            _ => spans.push((a, b, inside)),
        }
    }
    if spans.len() < 2 {
        let mut whole = path.clone();
        whole.curled = spans.first().is_some_and(|s| s.2);
        return Some(vec![whole]);
    }
    let mut parts = Vec::with_capacity(spans.len());
    for (k, (a, b, inside)) in spans.into_iter().enumerate() {
        let (p, at, ws) = sub_path(&pts, &attrs, &widths, &cum, a, b);
        let mut part =
            ExtrusionPath { points: p, attrs: at, widths: ws, closed: false, curled: inside, ..path.clone() };
        if k > 0 {
            continuation(&mut part);
        }
        parts.push(part);
    }
    Some(parts)
}

/// Największy zasięg dodatkowych obwodów nad nawisem od krawędzi podparcia [mm].
const MAX_EXTRA_REACH_MM: f64 = 20.0;

/// Dodatkowe obwody nad nawisami (uproszczone `extra_perimeters_on_overhangs`): część obszaru
/// wypełnienia, która nie leży na warstwie poniżej, wypełniają linie równoległe do krawędzi
/// podparcia, drukowane od niej na zewnątrz (każda opiera się na poprzedniej), zamiast mostu.
pub fn extra_perimeters(walls: &mut IslandWalls, below: &[ExPolygon], width: f64, height: f64) {
    if walls.fill_area.is_empty() || below.is_empty() {
        return;
    }
    let s = spacing(width, height);
    let unsupported = clip::opening(&clip::difference(&walls.fill_area, below), scaled(s / 2.0));
    if clip::area_mm2(&unsupported) < s * s {
        return;
    }
    // Wyspa bez oparcia na warstwie poniżej (np. na podporach) – zostaje most.
    if clip::intersection(&walls.fill_area, &clip::offset(below, scaled(s), Join::Miter)).is_empty() {
        return;
    }
    // Osie linii pół odstępu od krawędzi obszaru wypełnienia.
    let centers = clip::offset(&walls.fill_area, -scaled(s / 2.0), Join::Miter);
    let mut lines = Vec::new();
    let mut reach = 0.0;
    let steps = (MAX_EXTRA_REACH_MM / s).ceil() as usize;
    for k in 0..steps {
        let d = s / 2.0 + k as f64 * s;
        let ring = clip::offset(below, scaled(d), Join::Round);
        let curves: Vec<Polyline> = ring
            .iter()
            .flat_map(|e| std::iter::once(&e.contour).chain(&e.holes))
            .map(|poly| {
                let mut pts = poly.points.clone();
                pts.push(pts[0]);
                Polyline::new(pts)
            })
            .collect();
        let pieces: Vec<Polyline> =
            clip::clip_polylines(&curves, &centers).into_iter().filter(|l| l.length_mm() >= width).collect();
        if pieces.is_empty() {
            // Czy dalej jest jeszcze coś do pokrycia?
            let covered = clip::offset(below, scaled(d + s / 2.0), Join::Round);
            if clip::difference(&unsupported, &covered).is_empty() {
                break;
            }
            continue;
        }
        reach = d + s / 2.0;
        lines.extend(pieces);
    }
    if lines.is_empty() {
        return;
    }
    let covered = clip::difference(&clip::offset(below, scaled(reach), Join::Round), below);
    // Niepokryte resztki nawisu węższe niż linia (za ostatnią linią) też odpadają.
    let left = clip::difference(&unsupported, &covered);
    let slivers = clip::difference(&left, &clip::opening(&left, scaled(s / 2.0)));
    let removed = clip::union(&[covered, slivers].concat());
    walls.fill_area = clip::difference(&walls.fill_area, &removed);
    walls.overhang_lines = lines;
}

/// „Nawisy drukowalne”: każda warstwa dostaje pod spód stożek z warstwy wyżej zwężony
/// o `h · tan(kąt)` – nawis bardziej płaski niż `angle_deg` od pionu zamienia się w stożek.
/// Otwory większe niż `hole_mm2` w warstwie wyżej są przy tym wypełniane (mniejsze zostają).
pub fn make_printable(slices: &mut [Vec<ExPolygon>], specs: &[LayerSpec], angle_deg: f64, hole_mm2: f64) {
    if angle_deg >= 89.9 || slices.len() < 2 {
        return;
    }
    let tan = angle_deg.to_radians().tan();
    for i in (1..slices.len()).rev() {
        if slices[i].is_empty() {
            continue;
        }
        let upper: Vec<ExPolygon> = slices[i]
            .iter()
            .map(|e| ExPolygon {
                contour: e.contour.clone(),
                holes: e.holes.iter().filter(|h| h.area_mm2().abs() < hole_mm2).cloned().collect(),
            })
            .collect();
        let dist = specs[i].height * tan;
        let cone = clip::offset(&upper, -scaled(dist), Join::Miter);
        if cone.is_empty() {
            continue;
        }
        slices[i - 1] = clip::union(&[std::mem::take(&mut slices[i - 1]), cone].concat());
    }
}

/// Najdłuższy sufit wnęki zamieniany na dach 45° (`ceiling_teardrop`) [mm].
const TEARDROP_MAX_LENGTH_MM: f64 = 15.0;

/// Sufity płytkich wnęk jako dach 45° (jak otwory „łezki”): pod każdą warstwą obszar, który
/// warstwa wyżej przykrywa bez podparcia, dostaje pas zwężony o wysokość warstwy (45°) – tylko
/// gdy ten obszar jest mały: płytszy niż `max_depth` mm (nie mieści koła o tej średnicy), bez
/// otworów i nie dłuższy niż [`TEARDROP_MAX_LENGTH_MM`]. Duże nawisy i mosty zostają bez zmian.
pub fn teardrop_ceilings(slices: &mut [Vec<ExPolygon>], specs: &[LayerSpec], max_depth: f64) {
    if max_depth <= 0.0 || slices.len() < 2 {
        return;
    }
    let small = |c: &ExPolygon| {
        let Some(bb) = c.contour.bounding_box() else { return false };
        let longest = core_geom::unscaled((bb.max.x - bb.min.x).max(bb.max.y - bb.min.y));
        c.holes.is_empty()
            && longest <= TEARDROP_MAX_LENGTH_MM
            && clip::offset(std::slice::from_ref(c), -scaled(max_depth / 2.0), Join::Miter).is_empty()
    };
    for i in (1..slices.len()).rev() {
        if slices[i].is_empty() {
            continue;
        }
        let cone = clip::offset(&slices[i], -scaled(specs[i].height), Join::Miter);
        let add: Vec<ExPolygon> = clip::difference(&cone, &slices[i - 1]).into_iter().filter(|c| small(c)).collect();
        if add.is_empty() {
            continue;
        }
        slices[i - 1] = clip::union(&[std::mem::take(&mut slices[i - 1]), add].concat());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> ExPolygon {
        ExPolygon {
            contour: Polygon::new(vec![
                Point::from_mm(x0, y0),
                Point::from_mm(x1, y0),
                Point::from_mm(x1, y1),
                Point::from_mm(x0, y1),
            ]),
            holes: vec![],
        }
    }

    fn line(pts: &[(f64, f64)]) -> ExtrusionPath {
        ExtrusionPath::new(Role::InnerWall, pts.iter().map(|&(x, y)| Point::from_mm(x, y)).collect(), false, 0.4, 0.2)
    }

    #[test]
    fn levels_follow_unsupported_fraction() {
        let below = vec![rect(0.0, 0.0, 10.0, 10.0)];
        let mut map = OverhangMap::new(&below);
        // Oś linii 0,4 mm: krawędź podparcia x = 10.
        let at = |m: &mut OverhangMap, x: f64| m.level_at(Point::from_mm(x, 5.0), 0.4);
        assert_eq!(at(&mut map, 9.5), 0);
        assert_eq!(at(&mut map, 9.9), 1); // 25% poza
        assert_eq!(at(&mut map, 10.0), 2); // 50%
        assert_eq!(at(&mut map, 10.1), 3); // 75%
        assert_eq!(at(&mut map, 10.15), 4); // 87,5%
        assert_eq!(at(&mut map, 10.5), 5); // w powietrzu
    }

    #[test]
    fn wall_is_split_at_overhang_with_continuous_points() {
        let below = vec![rect(0.0, 0.0, 10.0, 10.0)];
        let mut map = OverhangMap::new(&below);
        // Linia od podpartej części (x < 9.8) do całkowicie w powietrzu (x > 10.2).
        let path = line(&[(5.0, 5.0), (15.0, 5.0)]);
        let parts = split_by_overhang(vec![path], &mut map);
        assert!(parts.len() >= 3, "{}", parts.len());
        assert_eq!(parts.first().unwrap().overhang, 0);
        assert_eq!(parts.last().unwrap().overhang, 5);
        // Stopnie rosną, fragmenty stykają się końcami, długość bez zmian.
        for w in parts.windows(2) {
            assert!(w[1].overhang > w[0].overhang);
            assert_eq!(w[0].end(), w[1].first());
            assert!(!w[1].retract && w[1].travel_via.is_empty());
        }
        let len: f64 = parts.iter().map(|p| p.length_mm()).sum();
        assert!((len - 10.0).abs() < 1e-3, "{len}");
    }

    #[test]
    fn supported_closed_loop_is_untouched() {
        let below = vec![rect(0.0, 0.0, 10.0, 10.0)];
        let mut map = OverhangMap::new(&below);
        let mut p = line(&[(1.0, 1.0), (9.0, 1.0), (9.0, 9.0), (1.0, 9.0)]);
        p.closed = true;
        let out = split_by_overhang(vec![p.clone()], &mut map);
        assert_eq!(out, vec![p]);
    }

    #[test]
    fn closed_loop_over_air_becomes_bridge_parts() {
        // Pętla wystająca w prawo poza podparcie.
        let below = vec![rect(0.0, 0.0, 10.0, 10.0)];
        let mut map = OverhangMap::new(&below);
        let mut p = line(&[(1.0, 1.0), (14.0, 1.0), (14.0, 9.0), (1.0, 9.0)]);
        p.closed = true;
        let out = split_by_overhang(vec![p.clone()], &mut map);
        assert!(out.iter().all(|q| !q.closed));
        assert_eq!(out[0].first(), p.first());
        assert_eq!(out.last().unwrap().end(), p.first());
        assert!(out.iter().any(|q| q.overhang == 5));
        let len: f64 = out.iter().map(|q| q.length_mm()).sum();
        assert!((len - p.length_mm()).abs() < 1e-3);
    }

    #[test]
    fn reversal_only_for_overhanging_loops() {
        let below = vec![rect(0.0, 0.0, 10.0, 10.0)];
        let map = OverhangMap::new(&below);
        let mut inside = line(&[(1.0, 1.0), (9.0, 1.0), (9.0, 9.0), (1.0, 9.0)]);
        inside.closed = true;
        let mut out = line(&[(1.0, 1.0), (12.0, 1.0), (12.0, 9.0), (1.0, 9.0)]);
        out.closed = true;
        let mut paths = vec![inside.clone(), out.clone()];
        reverse_overhanging(&mut paths, &map, 0.5);
        assert_eq!(paths[0], inside);
        assert_eq!(paths[1].points[0], out.points[0]);
        assert_eq!(paths[1].points[1], out.points[3]);
        // Próg 0: każda pętla.
        let mut paths = vec![inside.clone()];
        reverse_overhanging(&mut paths, &map, 0.0);
        assert_eq!(paths[0].points[1], inside.points[3]);
    }

    #[test]
    fn var_width_loop_keeps_segment_widths_when_reversed_and_split() {
        // Szerokości odcinków kończących się w punkcie: zamykający 0.6, p0→p1 0.5, p1→p2 0.4,
        // p2→p3 0.3.
        let below = vec![rect(0.0, 0.0, 10.0, 10.0)];
        let mut map = OverhangMap::new(&below);
        let mut p = line(&[(1.0, 1.0), (14.0, 1.0), (14.0, 9.0), (1.0, 9.0)]);
        p.closed = true;
        p.widths = vec![0.6, 0.5, 0.4, 0.3];
        let mut rev = vec![p.clone()];
        reverse_overhanging(&mut rev, &map, 0.0);
        // p0, p3, p2, p1: p1→p0 (0.5) zamyka, p0→p3 (0.6), p3→p2 (0.3), p2→p1 (0.4).
        assert_eq!(rev[0].widths, vec![0.5, 0.6, 0.3, 0.4]);
        // Podział według nawisu: każdy punkt ma szerokość swojego odcinka.
        let parts = split_by_overhang(vec![p], &mut map);
        assert!(parts.len() > 1);
        for q in &parts {
            assert_eq!(q.widths.len(), q.points.len());
            for i in 1..q.points.len() {
                let (a, b) = (q.points[i - 1], q.points[i]);
                let want = if a.y == b.y && a.y == Point::from_mm(0.0, 1.0).y {
                    0.5
                } else if a.x == b.x && a.x == Point::from_mm(14.0, 0.0).x {
                    0.4
                } else if a.y == b.y {
                    0.3
                } else {
                    0.6
                };
                assert_eq!(q.widths[i], want, "{a:?} → {b:?}");
            }
        }
    }

    fn parts(levels: &[(f64, u8)]) -> Vec<ExtrusionPath> {
        let mut x = 0.0;
        levels
            .iter()
            .map(|&(len, lvl)| {
                let mut p = line(&[(x, 0.0), (x + len, 0.0)]);
                p.overhang = lvl;
                x += len;
                p
            })
            .collect()
    }

    #[test]
    fn short_hanging_stretches_become_bridges() {
        // Zaczepiony z obu stron, 0.2 + 3 + 0.2 mm.
        let mut p = parts(&[(5.0, 0), (0.2, 3), (3.0, 5), (0.2, 3), (5.0, 1)]);
        mark_short_bridges(&mut p, false, 5.0);
        assert_eq!(p.iter().map(|q| q.bridge).collect::<Vec<_>>(), [false, true, true, true, false]);
        // Za długi.
        let mut p = parts(&[(5.0, 0), (6.0, 5), (5.0, 0)]);
        mark_short_bridges(&mut p, false, 5.0);
        assert!(p.iter().all(|q| !q.bridge));
        // Tylko 50–75% w powietrzu – zwykły nawis, nie most.
        let mut p = parts(&[(5.0, 0), (2.0, 3), (5.0, 0)]);
        mark_short_bridges(&mut p, false, 5.0);
        assert!(p.iter().all(|q| !q.bridge));
        // Zaczepiony z jednej strony (koniec linii w powietrzu).
        let mut p = parts(&[(5.0, 0), (2.0, 5)]);
        mark_short_bridges(&mut p, false, 5.0);
        assert!(p[1].bridge && !p[0].bridge);
        // Cała linia w powietrzu – nie ma o co zaczepić.
        let mut p = parts(&[(1.0, 5), (1.0, 4)]);
        mark_short_bridges(&mut p, false, 5.0);
        assert!(p.iter().all(|q| !q.bridge));
        // Pętla: ciąg przez szew liczony razem (2 + 2 mm).
        let mut p = parts(&[(2.0, 5), (10.0, 0), (2.0, 5)]);
        mark_short_bridges(&mut p, true, 3.0);
        assert!(p.iter().all(|q| !q.bridge));
        mark_short_bridges(&mut p, true, 5.0);
        assert!(p[0].bridge && p[2].bridge && !p[1].bridge);
    }

    #[test]
    fn curled_spots_slow_down_and_lift_travel() {
        // Warstwa niżej: wiszący odcinek 3 mm wzdłuż y = 0.
        let below = parts(&[(5.0, 0), (3.0, 5), (5.0, 0)]);
        let curled = curled_spots(&below);
        assert!(!curled.is_empty());
        assert!(curled.iter().any(|e| e.contains(Point::from_mm(6.5, 0.2))));
        assert!(!curled.iter().any(|e| e.contains(Point::from_mm(2.0, 0.0))));
        // Krótkie zagłębienie (0.5 mm) się nie podwija.
        assert!(curled_spots(&parts(&[(5.0, 0), (0.5, 5), (5.0, 0)])).is_empty());
        // Warstwa wyżej: ściana nad całością i przejazd w poprzek miejsca podwinięcia.
        let mut w = line(&[(0.0, 0.0), (13.0, 0.0)]);
        w.role = Role::OuterWall;
        let infill = ExtrusionPath::new(
            Role::SparseInfill,
            vec![Point::from_mm(6.5, 3.0), Point::from_mm(6.5, 6.0)],
            false,
            0.45,
            0.2,
        );
        let out = slow_down_over_curled(vec![w.clone(), infill], &curled, Some(Point::from_mm(6.5, -3.0)));
        let walls: Vec<&ExtrusionPath> = out.iter().filter(|p| p.role == Role::OuterWall).collect();
        assert_eq!(walls.iter().map(|p| p.curled).collect::<Vec<_>>(), [false, true, false]);
        let len: f64 = walls.iter().map(|p| p.length_mm()).sum();
        assert!((len - 13.0).abs() < 1e-3);
        // Przejazd z (6.5, -3) do (0, 0) omija pas, z końca ściany do (6.5, 3) – nie.
        assert!(!walls[0].hop);
        assert!(!out.last().unwrap().hop);
        let back = slow_down_over_curled(vec![w], &curled, Some(Point::from_mm(6.5, -3.0)));
        assert!(!back[0].hop);
        let mut cross = line(&[(6.5, 3.0), (8.0, 3.0)]);
        cross.role = Role::SparseInfill;
        let out = slow_down_over_curled(vec![cross], &curled, Some(Point::from_mm(6.5, -3.0)));
        assert!(out[0].hop && !out[0].curled);
    }

    #[test]
    fn teardrop_fills_only_small_ceilings() {
        let specs: Vec<LayerSpec> =
            (0..3).map(|i| LayerSpec { z: 0.2 * (i + 1) as f64, height: 0.2, slice_z: 0.0 }).collect();
        // Wnęka 4 × 1 mm w przedniej krawędzi kwadratu 20 mm pod pełną warstwą.
        let notched = clip::difference(&[rect(0.0, 0.0, 20.0, 20.0)], &[rect(8.0, -1.0, 12.0, 1.0)]);
        let mut slices = vec![notched.clone(), notched.clone(), vec![rect(0.0, 0.0, 20.0, 20.0)]];
        teardrop_ceilings(&mut slices, &specs, 1.5);
        // Warstwa pod sufitem: wnęka zapełniona od 0.2 mm w głąb, niżej od 0.4 mm.
        let filled = |s: &[ExPolygon], y: f64| s.iter().any(|e| e.contains(Point::from_mm(10.0, y)));
        assert!(filled(&slices[1], 0.5) && !filled(&slices[1], 0.1));
        assert!(filled(&slices[0], 0.7) && !filled(&slices[0], 0.3));
        // Głęboka wnęka (3 mm) zostaje.
        let deep = clip::difference(&[rect(0.0, 0.0, 20.0, 20.0)], &[rect(8.0, -1.0, 12.0, 3.0)]);
        let mut slices = vec![deep.clone(), deep.clone(), vec![rect(0.0, 0.0, 20.0, 20.0)]];
        teardrop_ceilings(&mut slices, &specs, 1.5);
        assert!(!filled(&slices[1], 1.5));
        // Długi płytki sufit (wnęka 18 mm) też zostaje.
        let long = clip::difference(&[rect(0.0, 0.0, 40.0, 20.0)], &[rect(2.0, -1.0, 38.0, 1.0)]);
        let mut slices = vec![long.clone(), long.clone(), vec![rect(0.0, 0.0, 40.0, 20.0)]];
        teardrop_ceilings(&mut slices, &specs, 1.5);
        assert!(!slices[1].iter().any(|e| e.contains(Point::from_mm(20.0, 0.5))));
    }

    #[test]
    fn outer_wall_overhang_detection() {
        let below = vec![rect(0.0, 0.0, 10.0, 10.0)];
        let closed = |x1: f64| {
            Polyline::new(vec![
                Point::from_mm(0.2, 0.2),
                Point::from_mm(x1, 0.2),
                Point::from_mm(x1, 9.8),
                Point::from_mm(0.2, 9.8),
                Point::from_mm(0.2, 0.2),
            ])
        };
        assert!(!outer_wall_hangs(&[closed(9.8)], &below, 0.45));
        assert!(outer_wall_hangs(&[closed(12.0)], &below, 0.45));
        assert!(!outer_wall_hangs(&[closed(12.0)], &[], 0.45));
    }

    #[test]
    fn printable_overhangs_add_cone_below() {
        // Warstwa 1: szeroki „kapelusz” 20 mm, warstwa 0: noga 4 mm.
        let specs: Vec<LayerSpec> =
            (0..2).map(|i| LayerSpec { z: 0.2 * (i + 1) as f64, height: 0.2, slice_z: 0.0 }).collect();
        let mut slices = vec![vec![rect(8.0, 8.0, 12.0, 12.0)], vec![rect(0.0, 0.0, 20.0, 20.0)]];
        make_printable(&mut slices, &specs, 45.0, 0.0);
        // Warstwa niżej: kapelusz zwężony o 0,2 mm.
        let a = clip::area_mm2(&slices[0]);
        assert!((a - 19.6f64.powi(2)).abs() < 0.05, "{a}");
        // Kąt 90° nic nie zmienia.
        let mut s2 = vec![vec![rect(8.0, 8.0, 12.0, 12.0)], vec![rect(0.0, 0.0, 20.0, 20.0)]];
        make_printable(&mut s2, &specs, 90.0, 0.0);
        assert!((clip::area_mm2(&s2[0]) - 16.0).abs() < 1e-6);
    }

    #[test]
    fn printable_overhangs_keep_small_holes() {
        let specs: Vec<LayerSpec> =
            (0..2).map(|i| LayerSpec { z: 0.2 * (i + 1) as f64, height: 0.2, slice_z: 0.0 }).collect();
        let mut hole = rect(9.0, 9.0, 11.0, 11.0).contour;
        hole.reverse();
        let top = ExPolygon { contour: rect(0.0, 0.0, 20.0, 20.0).contour, holes: vec![hole] };
        // Otwór 4 mm² < 10 mm² zostaje, przy 0 – wypełniony.
        let mut keep = vec![vec![], vec![top.clone()]];
        make_printable(&mut keep, &specs, 45.0, 10.0);
        assert!(!keep[0][0].holes.is_empty());
        let mut fill = vec![vec![], vec![top]];
        make_printable(&mut fill, &specs, 45.0, 0.0);
        assert!(fill[0][0].holes.is_empty());
    }

    #[test]
    fn extra_perimeters_cover_unsupported_fill() {
        let p = crate::regions::tests::params();
        // Wyspa 20 × 10, pod spodem tylko lewa połowa.
        let island = rect(0.0, 0.0, 20.0, 10.0);
        let mut w = crate::regions::make_walls(&island, &p, 0.2, false, false);
        let below = vec![rect(0.0, 0.0, 10.0, 10.0)];
        let before = clip::area_mm2(&w.fill_area);
        extra_perimeters(&mut w, &below, 0.45, 0.2);
        assert!(!w.overhang_lines.is_empty());
        // Wypełnienie zostaje tylko nad podparciem.
        let after = clip::area_mm2(&w.fill_area);
        assert!(after < before * 0.6, "{before} → {after}");
        let rest = clip::difference(&w.fill_area, &below);
        assert!(
            clip::area_mm2(&rest) < 0.5,
            "{} {:?}",
            clip::area_mm2(&rest),
            rest.iter().map(|e| e.contour.bounding_box()).collect::<Vec<_>>()
        );
        // Linie biegną od krawędzi podparcia na zewnątrz (x rośnie).
        let xs: Vec<f64> = w.overhang_lines.iter().map(|l| core_geom::unscaled(l.points[0].x)).collect();
        assert!(xs.first().unwrap() < xs.last().unwrap());
    }
}
