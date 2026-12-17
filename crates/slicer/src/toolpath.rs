// SPDX-License-Identifier: AGPL-3.0-or-later
//! Wynik cięcia: ścieżki ekstruzji pogrupowane w warstwy, w kolejności druku.

use core_geom::Point;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Skirt,
    Brim,
    OuterWall,
    InnerWall,
    GapFill,
    SparseInfill,
    SolidInfill,
    TopSolidInfill,
    BridgeInfill,
    /// Most wewnętrzny: pierwsza pełna warstwa nad rzadkim wypełnieniem.
    InternalBridgeInfill,
    Support,
    SupportInterface,
    Ironing,
    /// Wieża czyszcząca (zmiany filamentu).
    WipeTower,
}

impl Role {
    /// Nazwa w komentarzu `;TYPE:` (zgodna z PrusaSlicer – podgląd G-code w innych programach).
    pub fn gcode_name(self) -> &'static str {
        match self {
            Role::Skirt | Role::Brim => "Skirt/Brim",
            Role::OuterWall => "External perimeter",
            Role::InnerWall => "Perimeter",
            Role::GapFill => "Gap fill",
            Role::SparseInfill => "Internal infill",
            Role::SolidInfill => "Solid infill",
            Role::TopSolidInfill => "Top solid infill",
            Role::BridgeInfill => "Bridge infill",
            Role::InternalBridgeInfill => "Internal bridge infill",
            Role::Support => "Support material",
            Role::SupportInterface => "Support material interface",
            Role::Ironing => "Ironing",
            Role::WipeTower => "Wipe tower",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExtrusionPath {
    pub role: Role,
    /// Dla ścieżki zamkniętej ostatni punkt łączy się z pierwszym (punkt startu = szew).
    pub points: Vec<Point>,
    pub closed: bool,
    /// mm
    pub width: f64,
    /// mm
    pub height: f64,
    /// Punkty pośrednie przejazdu do początku ścieżki (objazd wewnątrz wyspy).
    pub travel_via: Vec<Point>,
    /// Przejazd sprawdzony jako mieszczący się w wyspie (od końca poprzedniej ścieżki): po
    /// wycieraniu, które przesuwa dyszę, przejazd wraca najpierw do tego punktu.
    pub travel_inside: bool,
    /// Czy przejazd do tej ścieżki może wymagać retrakcji (`false`: cały w obrębie wyspy).
    pub retract: bool,
    /// Mnożnik przepływu (ustawienia obiektu lub zakresu wysokości względem płyty).
    pub flow: f64,
    /// Filament (ekstruder, od 0), którym drukowana jest ścieżka.
    pub extruder: usize,
    /// Stopień nawisu ściany względem warstwy poniżej (0 = podparta, 1–4 = ćwiartki
    /// niepodpartej szerokości linii, 5 = cała w powietrzu); prędkość wybiera generator G-code.
    pub overhang: u8,
    /// Prędkość odcinka nawisu z ustawień obiektu / zakresu wysokości, z którego pochodzi
    /// ścieżka (0 = bez zmiany); `None` = prędkość z ustawień płyty.
    pub overhang_speed: Option<f64>,
    /// Krótki nawis ściany drukowany jak most (`short_overhang_bridge`): przepływ, prędkość
    /// i wentylator mostu.
    pub bridge: bool,
    /// Odcinek ściany nad miejscem, gdzie krawędź nawisu warstwy poniżej mogła się podwinąć
    /// (`slowdown_for_curled_perimeters`) – wolniej.
    pub curled: bool,
    /// Przejazd do początku ścieżki przecina podwiniętą krawędź nawisu – z podniesieniem dyszy.
    pub hop: bool,
    /// Grupa obiektów (własne ustawienia), z której pochodzi ścieżka; 0 dla ścieżek
    /// wspólnych płyty (skirt, podpory, wieża).
    pub group: usize,
    /// Atrybuty punktów (puste = brak; inaczej tyle co `points`): przesunięcie Z i mnożnik
    /// przepływu odcinka kończącego się w punkcie (szew szalowy).
    pub attrs: Vec<PointAttr>,
    /// Szerokości odcinków [mm] (puste = stała `width`; inaczej tyle co `points`): szerokość
    /// odcinka kończącego się w punkcie, jak w `attrs` (w ścieżce zamkniętej `widths[0]` –
    /// odcinek zamykający). Pętla Arachne o zmiennej szerokości jest jedną ścieżką zamkniętą
    /// (szew, szew szalowy, odwracanie nawisów); [`split_var_widths`] dzieli ją na końcu na
    /// ścieżki o stałej szerokości, a `width` to do tego czasu szerokość średnia.
    pub widths: Vec<f64>,
    /// Pas rammingu na wieży (jedna dysza, MMU): generator G-code wyciska tu stary filament
    /// według profilu rammingu przed jego wyciągnięciem.
    pub ramming: bool,
    /// Ścieżka drukowana nowym filamentem zaraz po zmianie, żeby wypłukać w niej dyszę
    /// (płukanie w wypełnienie, podpory albo obiekt ofiarny – Orca `flush_into_*`).
    pub purge: bool,
    /// Objętość [mm³], którą drukarka sama wypłukuje w G-code zmiany filamentu przed tą ścieżką
    /// (Bambu `flush_length`); czytana tylko przy zmianie filamentu przed ścieżką.
    pub flush: f64,
    /// Dojazd do początku od środka (Orca `wipe_before_external_loop`): przejazd kończy się
    /// w tym punkcie, tam powrót filamentu po retrakcji, dalej ruch bez wytłaczania na początek.
    pub approach: Option<Point>,
    /// Ruch bez wytłaczania do tego punktu po końcu ścieżki (Orca `wipe_on_loops`: „move
    /// inwards before travel”).
    pub exit: Option<Point>,
    /// Długość całej pętli ściany [mm], z której pochodzi ścieżka (przed podziałem na odcinki
    /// nawisów i szerokości); 0 – nie pętla. Do prędkości małych obwodów (`small_perimeter_speed`).
    pub loop_len: f64,
    /// Pas płukania na wieży na styku materiałów (Orca `enable_tower_interface_features`):
    /// generator G-code ustawia przed nim temperaturę styku i wytłacza filament wstępnie.
    pub tower_interface: bool,
}

/// Atrybut punktu ścieżki.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointAttr {
    /// Przesunięcie Z względem góry warstwy [mm] (≤ 0).
    pub dz: f64,
    /// Mnożnik przepływu odcinka kończącego się w tym punkcie.
    pub flow: f64,
    /// Ograniczenie prędkości odcinka (rampa szwu szalowego, Orca `scarf_joint_speed`): 0 = bez,
    /// dodatnie – mm/s, ujemne – ułamek prędkości ścieżki (np. −0,5 = 50%).
    pub speed: f64,
}

impl Default for PointAttr {
    fn default() -> Self {
        PointAttr { dz: 0.0, flow: 1.0, speed: 0.0 }
    }
}

impl PointAttr {
    /// Prędkość odcinka przy prędkości ścieżki `v` [mm/s].
    pub fn limit(&self, v: f64) -> f64 {
        if self.speed > 0.0 {
            v.min(self.speed)
        } else if self.speed < 0.0 {
            v.min(v * -self.speed)
        } else {
            v
        }
    }
}

impl ExtrusionPath {
    pub fn new(role: Role, points: Vec<Point>, closed: bool, width: f64, height: f64) -> Self {
        ExtrusionPath {
            role,
            points,
            closed,
            width,
            height,
            travel_via: Vec::new(),
            travel_inside: false,
            retract: true,
            flow: 1.0,
            extruder: 0,
            overhang: 0,
            overhang_speed: None,
            bridge: false,
            curled: false,
            hop: false,
            group: 0,
            attrs: Vec::new(),
            widths: Vec::new(),
            ramming: false,
            purge: false,
            flush: 0.0,
            approach: None,
            exit: None,
            loop_len: 0.0,
            tower_interface: false,
        }
    }

    pub fn first(&self) -> Point {
        self.points[0]
    }

    /// Punkt, w którym dysza kończy ścieżkę.
    pub fn end(&self) -> Point {
        if self.closed { self.points[0] } else { *self.points.last().unwrap() }
    }

    pub fn length_mm(&self) -> f64 {
        let mut len: f64 = self.points.windows(2).map(|w| w[0].distance_to(w[1])).sum();
        if self.closed && self.points.len() > 2 {
            len += self.points.last().unwrap().distance_to(self.points[0]);
        }
        len / core_geom::SCALE
    }
}

/// Dzieli ścieżki o zmiennej szerokości (`widths`) na kolejne ścieżki otwarte o (prawie)
/// stałej szerokości – odcinki w granicach `tolerance` mm od pierwszego odcinka grupy, szerokość
/// grupy to średnia ważona długością (ta sama objętość). Kolejne części zaczynają się tam, gdzie
/// kończy się poprzednia (bez przejazdu i retrakcji); atrybuty punktów (szew szalowy) idą
/// z punktami. Pętla o jednej szerokości zostaje zamknięta.
pub fn split_var_widths(paths: Vec<ExtrusionPath>, tolerance: f64) -> Vec<ExtrusionPath> {
    let mut out = Vec::with_capacity(paths.len());
    for mut path in paths {
        let n = path.points.len();
        if path.widths.is_empty() || path.widths.len() != n || n < 2 {
            path.widths.clear();
            out.push(path);
            continue;
        }
        let mut pts = path.points.clone();
        let mut ws = std::mem::take(&mut path.widths);
        let mut attrs = path.attrs.clone();
        let with_attrs = attrs.len() == n;
        if path.closed {
            pts.push(pts[0]);
            ws.push(ws[0]);
            if with_attrs {
                attrs.push(attrs[0]);
            }
        }
        // Grupy odcinków: (pierwszy punkt, ostatni punkt, suma szerokość·długość, długość).
        let mut runs: Vec<(usize, usize, f64, f64)> = Vec::new();
        let mut first_w = f64::NAN;
        for j in 1..pts.len() {
            let l = pts[j - 1].distance_to(pts[j]);
            let w = ws[j];
            if l > 0.0 && !first_w.is_nan() && (w - first_w).abs() > tolerance {
                first_w = f64::NAN;
                let a = runs.last().unwrap().1;
                runs.push((a, a, 0.0, 0.0));
            }
            if runs.is_empty() {
                runs.push((0, 0, 0.0, 0.0));
            }
            if l > 0.0 && first_w.is_nan() {
                first_w = w;
            }
            let r = runs.last_mut().unwrap();
            r.1 = j;
            r.2 += w * l;
            r.3 += l;
        }
        let mean = |r: &(usize, usize, f64, f64)| if r.3 > 0.0 { r.2 / r.3 } else { path.width };
        if runs.len() == 1 {
            path.width = mean(&runs[0]);
            out.push(path);
            continue;
        }
        for (k, r) in runs.iter().enumerate() {
            let mut part = ExtrusionPath {
                points: pts[r.0..=r.1].to_vec(),
                attrs: if with_attrs { attrs[r.0..=r.1].to_vec() } else { Vec::new() },
                closed: false,
                width: mean(r),
                ..path.clone()
            };
            if k > 0 {
                part.travel_via.clear();
                part.travel_inside = false;
                part.retract = false;
                part.approach = None;
            }
            if k + 1 < runs.len() {
                part.exit = None;
            }
            out.push(part);
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct LayerToolpaths {
    /// Numer warstwy od pierwszej warstwy obiektu (przy druku po obiekcie każdy obiekt zaczyna
    /// od 0: pierwsza warstwa, chłodzenie i temperatury jak na początku wydruku).
    pub index: usize,
    /// Wysokość górnej krawędzi warstwy, mm.
    pub z: f64,
    pub height: f64,
    pub paths: Vec<ExtrusionPath>,
    /// Warstwa trybu wazy: obwód drukowany z Z rosnącym od poprzedniej warstwy do `z`.
    pub spiral: bool,
    /// Ustawienia filamentu/drukarki zmienione od tej warstwy (zakresy wysokości, kalibracje).
    pub overrides: LayerOverrides,
    /// Druk po obiekcie: obiekt (indeks w liście obiektów płyty), którego jest ta warstwa;
    /// warstwy kolejnych obiektów następują po sobie, a Z wraca w dół. `None` – druk warstwami.
    pub object: Option<usize>,
}

/// Wartości z zakresu wysokości lub ustawień obiektu, które różnią się od ustawień płyty
/// i zmieniają G-code warstwy (jedna dysza – obowiązują całą warstwę).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LayerOverrides {
    pub nozzle_temperature: Option<f64>,
    pub pressure_advance: Option<f64>,
    pub retraction_length: Option<f64>,
    pub retraction_speed: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct SliceResult {
    pub layers: Vec<LayerToolpaths>,
    pub warnings: Vec<String>,
    /// Czas etapów cięcia w kolejności wykonania (diagnostyka: `plyline-cli slice --timings`).
    pub timings: Vec<(Stage, std::time::Duration)>,
}

/// Etap silnika cięcia (pomiar czasu).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stage {
    /// Przygotowanie: skalowanie skurczu, złożenie płyty, kontrola stołu i szczelności, wysokości warstw.
    Prepare,
    /// Cięcie siatki płaszczyznami → kontury (z kompensacjami XY).
    Slice,
    /// Obwody (ściany, cienkie ściany).
    Walls,
    /// Podział wnętrza: rzadkie / pełne / górne / mosty.
    Surfaces,
    /// Wypełnienie i ścieżki wysp (także wypełnianie szczelin, prasowanie).
    Infill,
    /// Podpory.
    Supports,
    /// Skirt / brim, wieża czyszcząca, kolejność ścieżek, szew, przejazdy.
    Ordering,
}

impl Stage {
    /// Stały identyfikator (angielski, nietłumaczony).
    pub fn id(self) -> &'static str {
        match self {
            Stage::Prepare => "prepare",
            Stage::Slice => "slice",
            Stage::Walls => "walls",
            Stage::Surfaces => "surfaces",
            Stage::Infill => "infill",
            Stage::Supports => "supports",
            Stage::Ordering => "ordering",
        }
    }
}

impl SliceResult {
    /// Filament pierwszej ścieżki wydruku.
    pub fn initial_extruder(&self) -> usize {
        self.layers.iter().flat_map(|l| &l.paths).next().map(|p| p.extruder).unwrap_or(0)
    }

    /// Filamenty użyte w wydruku (rosnąco).
    pub fn used_extruders(&self) -> Vec<usize> {
        let mut v: Vec<usize> = self.layers.iter().flat_map(|l| &l.paths).map(|p| p.extruder).collect();
        v.sort_unstable();
        v.dedup();
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(widths: &[f64]) -> ExtrusionPath {
        let pts = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        let mut p = ExtrusionPath::new(
            Role::OuterWall,
            pts.iter().map(|&(x, y)| Point::from_mm(x, y)).collect(),
            true,
            0.45,
            0.2,
        );
        p.widths = widths.to_vec();
        p
    }

    #[test]
    fn var_width_loop_splits_into_touching_runs() {
        // Odcinek zamykający (widths[0]) i pierwszy szerszy, reszta wąska.
        let out = split_var_widths(vec![square(&[0.6, 0.6, 0.4, 0.4])], 0.025);
        assert_eq!(out.len(), 3);
        assert!(out.iter().all(|p| !p.closed && p.widths.is_empty()));
        assert!((out[0].width - 0.6).abs() < 1e-9 && (out[1].width - 0.4).abs() < 1e-9);
        assert!((out[2].width - 0.6).abs() < 1e-9);
        for w in out.windows(2) {
            assert_eq!(*w[0].points.last().unwrap(), w[1].points[0]);
            assert!(!w[1].retract && w[1].travel_via.is_empty());
        }
        assert_eq!(*out[2].points.last().unwrap(), out[0].points[0]);
        let len: f64 = out.iter().map(ExtrusionPath::length_mm).sum();
        assert!((len - 40.0).abs() < 1e-9);
        // Ta sama objętość (szerokość × długość).
        let vol: f64 = out.iter().map(|p| p.width * p.length_mm()).sum();
        assert!((vol - 10.0 * (0.6 + 0.6 + 0.4 + 0.4)).abs() < 1e-9);
    }

    #[test]
    fn near_constant_loop_stays_closed() {
        let out = split_var_widths(vec![square(&[0.50, 0.51, 0.49, 0.50])], 0.025);
        assert_eq!(out.len(), 1);
        assert!(out[0].closed && out[0].widths.is_empty());
        assert!((out[0].width - 0.5).abs() < 1e-9);
        // Bez szerokości – bez zmian.
        let plain = square(&[]);
        assert_eq!(split_var_widths(vec![plain.clone()], 0.025), vec![plain]);
    }

    #[test]
    fn attributes_follow_their_points() {
        let mut p = square(&[0.6, 0.6, 0.4, 0.4]);
        p.attrs = (0..4).map(|i| PointAttr { dz: -0.01 * i as f64, ..Default::default() }).collect();
        let out = split_var_widths(vec![p], 0.025);
        let attrs: Vec<f64> = out.iter().flat_map(|q| q.attrs.iter().map(|a| a.dz)).collect();
        // Punkty 0,1 | 1,2,3 | 3,0 (styki powtórzone).
        assert_eq!(attrs, vec![0.0, -0.01, -0.01, -0.02, -0.03, -0.03, 0.0]);
    }
}
