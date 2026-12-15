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
    /// Grupa obiektów (własne ustawienia), z której pochodzi ścieżka; 0 dla ścieżek
    /// wspólnych płyty (skirt, podpory, wieża).
    pub group: usize,
    /// Atrybuty punktów (puste = brak; inaczej tyle co `points`): przesunięcie Z i mnożnik
    /// przepływu odcinka kończącego się w punkcie (szew szalowy).
    pub attrs: Vec<PointAttr>,
    /// Pas rammingu na wieży (jedna dysza, MMU): generator G-code wyciska tu stary filament
    /// według profilu rammingu przed jego wyciągnięciem.
    pub ramming: bool,
}

/// Atrybut punktu ścieżki.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointAttr {
    /// Przesunięcie Z względem góry warstwy [mm] (≤ 0).
    pub dz: f64,
    /// Mnożnik przepływu odcinka kończącego się w tym punkcie.
    pub flow: f64,
}

impl Default for PointAttr {
    fn default() -> Self {
        PointAttr { dz: 0.0, flow: 1.0 }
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
            group: 0,
            attrs: Vec::new(),
            ramming: false,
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

#[derive(Debug, Clone, PartialEq)]
pub struct LayerToolpaths {
    pub index: usize,
    /// Wysokość górnej krawędzi warstwy, mm.
    pub z: f64,
    pub height: f64,
    pub paths: Vec<ExtrusionPath>,
    /// Warstwa trybu wazy: obwód drukowany z Z rosnącym od poprzedniej warstwy do `z`.
    pub spiral: bool,
    /// Ustawienia filamentu/drukarki zmienione od tej warstwy (zakresy wysokości, kalibracje).
    pub overrides: LayerOverrides,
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
