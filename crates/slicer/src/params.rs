// SPDX-License-Identifier: AGPL-3.0-or-later
//! Parametry geometryczne cięcia odczytane z rozwiązanej konfiguracji.
//! (Prędkości, temperatury i chłodzenie czyta generator G-code.)

use config::ResolvedConfig;
use std::f64::consts::PI;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WallSequence {
    InnerOuter,
    OuterInner,
    /// Od trzeciego obwodu do środka, potem zewnętrzny, na końcu drugi (Orca: inner/outer/inner).
    InnerOuterInner,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Seam {
    #[default]
    Aligned,
    Nearest,
    Rear,
    Random,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SparsePattern {
    Lines,
    Grid,
    Concentric,
    Cubic,
    Gyroid,
    Honeycomb,
}

/// Prasowanie górnych powierzchni.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ironing {
    /// Wszystkie górne powierzchnie.
    Top,
    /// Tylko powierzchnie, nad którymi nie ma już nic (najwyższe).
    Topmost,
    /// Wszystkie pełne powierzchnie (także wewnętrzne).
    All,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IroningParams {
    pub kind: Ironing,
    /// Odstęp linii prasowania [mm].
    pub spacing: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SolidPattern {
    /// Linie łączone w zygzak, kolejność monotoniczna (`monotonic`).
    Lines,
    /// Kolejność monotoniczna, każda linia osobno – bez łączników (`monotonic_lines`).
    MonotonicLines,
    /// Zygzak w kolejności najbliższego końca (`rectilinear`).
    Rectilinear,
    Concentric,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Brim {
    None,
    Outer,
    Inner,
    Both,
    /// Tylko „uszy” w ostrych narożnikach (Orca `brim_ears`).
    Ears,
}

/// Skirt, brim, osłona i tratwa – ustawienia płyty poza liczbą/odstępem skirtu i szerokością
/// brimu (te są w [`Params`]). `Default` = jak przed dodaniem tych ustawień.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Adhesion {
    /// Liczba warstw ze skirtem (`skirt_height`).
    pub skirt_height: usize,
    /// Osłona: skirt na całej wysokości (`draft_shield = enabled`).
    pub draft_shield: bool,
    /// Po pierwszej warstwie tylko jedna pętla skirtu/osłony (`single_loop_draft_shield`).
    pub single_loop: bool,
    /// Najmniejsza długość filamentu [mm] wyciśnięta w skirt (`min_skirt_length`, 0 = bez).
    pub min_skirt_length: f64,
    /// Skirt wokół każdego obiektu osobno (`skirt_type = perobject`); inaczej jeden wokół
    /// otoczki wypukłej wszystkiego (`combined`).
    pub skirt_per_object: bool,
    /// Kąt punktu startu skirtu od środka [°] (`skirt_start_angle`, 0 = w prawo, CCW dodatnio).
    pub skirt_start_angle: f64,
    /// Przekrój filamentu [mm²] (do `min_skirt_length`).
    pub filament_area: f64,
    /// Odstęp brimu od obiektu [mm] (`brim_object_gap`).
    pub brim_gap: f64,
    /// Uszy brimu: największy kąt narożnika [°] i długość wykrywania [mm].
    pub ears_max_angle: f64,
    pub ears_detection_length: f64,
    /// Brim wokół obrysu po kompensacji stopy słonia (`brim_use_efc_outline`).
    pub brim_efc_outline: bool,
    pub raft: Option<RaftParams>,
}

impl Default for Adhesion {
    fn default() -> Self {
        Adhesion {
            skirt_height: 1,
            draft_shield: false,
            single_loop: false,
            min_skirt_length: 0.0,
            // Orca: `skirt_type` = combined.
            skirt_per_object: false,
            skirt_start_angle: -135.0,
            filament_area: PI * 0.875 * 0.875,
            brim_gap: 0.0,
            ears_max_angle: 125.0,
            ears_detection_length: 1.0,
            brim_efc_outline: false,
            raft: None,
        }
    }
}

/// Tratwa pod obiektami (Orca `raft_layers` > 0). Warstwy jak w Orca `SlicingParameters`:
/// połowa (w górę) to warstwy styku, reszta to podstawa; pierwsza warstwa ma wysokość
/// pierwszej warstwy, pozostałe co najmniej ¾ średnicy dyszy.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RaftParams {
    pub layers: usize,
    /// Odstęp Z między tratwą a obiektem [mm] (0 przy rozpuszczalnym styku).
    pub contact_distance: f64,
    /// Poszerzenie tratwy wokół obiektu [mm].
    pub expansion: f64,
    /// Gęstość i dodatkowe poszerzenie pierwszej warstwy.
    pub first_layer_density: f64,
    pub first_layer_expansion: f64,
    /// Grubość warstw tratwy nad pierwszą: max(wysokość warstwy, ¾ średnicy dyszy) – Orca
    /// liczy tak samo podstawę i styk.
    pub layer_height: f64,
}

impl RaftParams {
    /// Liczba warstw podstawy (reszta to warstwy styku).
    pub fn base_layers(&self) -> usize {
        self.layers - self.layers.div_ceil(2)
    }

    /// Grubości warstw tratwy od dołu.
    pub fn heights(&self, first_layer_height: f64) -> Vec<f64> {
        if self.layers == 0 {
            return Vec::new();
        }
        (0..self.layers).map(|i| if i == 0 { first_layer_height } else { self.layer_height }).collect()
    }
}

/// Styl zwykłych podpór (Orca `support_style`): siatka bloków albo dokładnie pod nawisem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SupportStyle {
    #[default]
    Snug,
    Grid,
}

/// Wzór podstawy podpór (Orca `support_base_pattern`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SupportBasePattern {
    #[default]
    Rectilinear,
    /// Linie w kierunkach naprzemiennych co warstwę.
    RectilinearGrid,
    Honeycomb,
    /// Same ściany, bez wypełnienia.
    Hollow,
}

/// Wzór warstw styku (Orca `support_interface_pattern`, `auto` rozstrzygnięty).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InterfacePattern {
    #[default]
    Rectilinear,
    /// Linie ±45° od kierunku styku na zmianę co warstwę.
    Interlaced,
    Concentric,
    Grid,
}

/// Prasowanie górnej warstwy styku podpór (`support_ironing`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SupportIroning {
    pub spacing: f64,
    /// Przepływ względem linii styku (0..1).
    pub flow: f64,
    pub concentric: bool,
}

/// Styl podpór drzewiastych (Orca `support_style` przy `support_type = tree`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TreeStyle {
    #[default]
    Slim,
    /// Gałęzie łączą się mniej chętnie.
    Strong,
    /// Pod dużymi płaskimi nawisami zwykłe podpory.
    Hybrid,
    /// Ustawienia `*_organic`.
    Organic,
}

#[derive(Debug, Clone)]
pub struct Params {
    pub layer_height: f64,
    pub first_layer_height: f64,
    pub first_layer_width: f64,
    pub outer_wall_width: f64,
    pub inner_wall_width: f64,
    pub infill_width: f64,
    /// Pełne wypełnienie wewnętrzne (`internal_solid_infill_line_width`).
    pub solid_width: f64,
    pub top_width: f64,
    pub wall_loops: usize,
    pub wall_sequence: WallSequence,
    pub top_layers: usize,
    pub bottom_layers: usize,
    /// 0..1
    pub sparse_density: f64,
    pub sparse_pattern: SparsePattern,
    pub top_pattern: SolidPattern,
    pub bottom_pattern: SolidPattern,
    /// stopnie
    pub infill_angle: f64,
    /// 0..1 szerokości linii
    pub infill_overlap: f64,
    /// Kotwica rzadkiego wypełnienia (`infill_anchor`): (mm albo % odstępu linii, czy %).
    pub infill_anchor: (f64, bool),
    /// Najdłuższe połączenie linii wzdłuż brzegu (`infill_anchor_max`), jak wyżej.
    pub infill_anchor_max: (f64, bool),
    pub seam: Seam,
    pub resolution: f64,
    pub elephant_foot: f64,
    /// Okrągłe otwory jako polyhole (None = wyłączone).
    pub polyhole: Option<crate::polyhole::PolyholeParams>,
    /// Skala XY i Z kompensująca skurcz filamentu (1 = bez zmian).
    pub shrink_xy: f64,
    pub shrink_z: f64,
    /// Kompensacja konturów i otworów XY [mm]: dodatnia powiększa kontur / otwór.
    pub contour_comp: f64,
    pub hole_comp: f64,
    /// Podniesienie stropów nad pustką (otwory poziome, mosty) [mm].
    pub roof_raise: f64,
    pub skirt_loops: usize,
    pub skirt_distance: f64,
    pub brim: Brim,
    pub brim_width: f64,
    /// Pozostałe ustawienia skirtu, brimu, osłony i tratwy.
    pub adhesion: Adhesion,
    pub bed_x: f64,
    pub bed_y: f64,
    pub bed_center_origin: bool,
    pub bed_circle: bool,
    pub max_height: f64,
    pub support: Option<SupportParams>,
    /// Mosty zewnętrzne (nad pustką) i wewnętrzne (pełne wypełnienie nad rzadkim).
    pub bridge: BridgeParams,
    /// Warstwy cegiełkowe: na nieparzystych warstwach o jeden obwód mniej, szerszy.
    pub brick_layers: bool,
    /// Tryb wazy: nad warstwami dolnymi tylko jeden obwód zewnętrzny drukowany spiralnie.
    pub spiral: bool,
    /// Przejazdy wewnątrz wysp.
    pub travel: crate::travel::TravelOpts,
    /// Ustawienia filamentu i drukarki, które zakres wysokości / obiekt może zmienić w G-code.
    pub gcode: GcodeParams,
    /// Cienkie ściany linią środkową o zmiennej szerokości.
    pub thin_walls: bool,
    /// Wypełnianie szczelin między obwodami.
    pub gap_fill: bool,
    /// Zmienna wysokość warstw (dla całej płyty, z ustawień globalnych).
    pub adaptive: Option<crate::adaptive::AdaptiveParams>,
    pub ironing: Option<IroningParams>,
    /// Liczba filamentów (ekstruderów) płyty.
    pub extruders: usize,
    /// Filamenty typów linii obiektu i podpór.
    pub tools: Tools,
    /// Wieża czyszcząca przy zmianach filamentu (None = wyłączona).
    pub tower: Option<TowerParams>,
    /// Objętości płukania przy zmianach filamentu (ustawienia płyty).
    pub purge: PurgeParams,
    /// Gdzie wolno wypłukać dyszę po zmianie filamentu zamiast na wieży (ustawienia obiektu).
    pub flush_into: FlushInto,
    /// Struktura zazębiająca między filamentami (None = wyłączona).
    pub interlock: Option<crate::interlock::InterlockParams>,
    /// Segmentacja malowania kolorów (głębokość regionów).
    pub mmu: crate::mmu::MmuParams,
    /// Wytrzymałość wypełnienia: pionowe powłoki, stopniowanie, próg pola, łączenie warstw.
    pub infill_opts: InfillOpts,
    /// Szew szalowy, nawisy, jedna ściana na górze, fuzzy skin.
    pub walls_ext: WallFeatures,
    /// Ustawienia, których silnik jeszcze nie obsługuje (do ostrzeżeń).
    pub unsupported: Vec<String>,
}

/// Opcje wypełnienia wpływające na wytrzymałość (`Default` = wszystkie wyłączone).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct InfillOpts {
    /// Pełne wypełnienie tam, gdzie obwody sąsiednich warstw (w zasięgu powłok górnych
    /// i dolnych) nie pokrywają skosu / stopnia (`ensure_vertical_shell_thickness`).
    pub ensure_vertical_shells: bool,
    /// Ile razy gęstość wypełnienia spada o połowę w głąb od górnych powierzchni (Cura).
    pub gradual_steps: usize,
    /// Wysokość jednego stopnia gęstości [mm].
    pub gradual_step_height: f64,
    /// Obszary rzadkiego wypełnienia mniejsze niż to pole [mm²] stają się pełne.
    pub solid_threshold_area: f64,
    /// Łączenie rzadkiego wypełnienia kilku warstw: największa wysokość łączonej linii [mm]
    /// (`None` = wyłączone).
    pub combine_max_height: Option<f64>,
    /// Najmniejsza grubość powłoki górnej [mm]: gdy `top_layers` warstw jest cieńsze
    /// (cienkie warstwy), powłoka dostaje kolejne warstwy (0 = tylko liczba warstw).
    pub top_shell_thickness: f64,
    /// Jak `top_shell_thickness`, dla powłoki dolnej.
    pub bottom_shell_thickness: f64,
}

/// Dodatkowe funkcje ścian (nazwy ustawień jak w OrcaSlicerze).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WallFeatures {
    /// Szew szalowy (`seam_slope_type`); None = wyłączony.
    pub scarf: Option<ScarfParams>,
    /// Podział ścian według stopnia nawisu (`enable_overhang_speed`): prędkości stopni 1…5
    /// (`overhang_1_4_speed` … `overhang_4_4_speed`, `bridge_speed`; 0 = bez zmiany).
    pub overhang_speed: Option<[f64; 5]>,
    /// Dodatkowe obwody nad nawisami (`extra_perimeters_on_overhangs`).
    pub extra_perimeters_on_overhangs: bool,
    /// Odwracanie kierunku ścian z nawisem na parzystych warstwach – próg [ułamek szerokości linii].
    pub overhang_reverse: Option<f64>,
    /// Nawisy drukowalne (`make_overhang_printable`): (kąt od pionu [°], największe zachowane pole otworu [mm²]).
    pub printable_overhangs: Option<(f64, f64)>,
    /// Krótkie nawisy ścian jak mosty (`short_overhang_bridge`): (największa długość
    /// niepodpartego odcinka [mm], prędkość mostu `bridge_speed` [mm/s]).
    pub short_bridge: Option<(f64, f64)>,
    /// Zwalnianie nad podwiniętymi krawędziami nawisów warstwy poniżej i podnoszenie dyszy
    /// przy przejazdach nad nimi (`slowdown_for_curled_perimeters`).
    pub curled_slowdown: bool,
    /// Ściany wewnętrzne przed zewnętrzną na wyspach z nawisem ściany zewnętrznej
    /// (`overhang_inner_walls_first`).
    pub inner_first_on_overhang: bool,
    /// Sufity płytkich wnęk jako dach 45° (`ceiling_teardrop`): największa głębokość [mm].
    pub ceiling_teardrop: Option<f64>,
    /// Jedna ściana na górnych powierzchniach (`only_one_wall_top`): najmniejsza szerokość powierzchni [mm].
    pub one_wall_top: Option<f64>,
    /// Fuzzy skin.
    pub fuzzy: Option<FuzzyParams>,
    /// Generator obwodów Arachne (`wall_generator = arachne`); `None` = klasyczny.
    pub arachne: Option<crate::arachne::ArachneParams>,
}

/// Rodzaj pętli z szwem szalowym.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScarfKind {
    /// Tylko kontury zewnętrzne (Orca: „Contour”).
    External,
    /// Kontury i otwory (Orca: „Contour and hole”).
    All,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScarfParams {
    pub kind: ScarfKind,
    /// Wysokość początku rampy nad poprzednią warstwą [mm].
    pub start_height: f64,
    /// Rampa przez całą pętlę.
    pub entire_loop: bool,
    /// Długość rampy [mm].
    pub length: f64,
    /// Liczba stopni przepływu na rampie.
    pub steps: usize,
    /// Także ściany wewnętrzne.
    pub inner_walls: bool,
}

/// Które ściany dostają fuzzy skin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FuzzyKind {
    /// Zewnętrzna ściana konturów (bez otworów).
    External,
    /// Zewnętrzna ściana konturów i otworów.
    All,
    /// Wszystkie ściany.
    AllWalls,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FuzzyParams {
    pub kind: FuzzyKind,
    /// Największe przesunięcie punktu w bok [mm].
    pub thickness: f64,
    /// Średni odstęp punktów [mm].
    pub point_distance: f64,
}

impl WallFeatures {
    pub fn from_config(cfg: &ResolvedConfig) -> WallFeatures {
        let scarf_kind = match text(cfg, "seam_slope_type").as_str() {
            "external" => Some(ScarfKind::External),
            "all" => Some(ScarfKind::All),
            _ => None,
        };
        let fuzzy_kind = match text(cfg, "fuzzy_skin").as_str() {
            "external" => Some(FuzzyKind::External),
            "all" => Some(FuzzyKind::All),
            "allwalls" => Some(FuzzyKind::AllWalls),
            _ => None,
        };
        let inner_w = num(cfg, "inner_wall_line_width");
        WallFeatures {
            scarf: scarf_kind.map(|kind| ScarfParams {
                kind,
                start_height: num(cfg, "seam_slope_start_height").max(0.0),
                entire_loop: flag(cfg, "seam_slope_entire_loop"),
                length: num(cfg, "seam_slope_min_length").max(0.0),
                steps: (num(cfg, "seam_slope_steps").round() as i64).max(1) as usize,
                inner_walls: flag(cfg, "seam_slope_inner_walls"),
            }),
            overhang_speed: flag(cfg, "enable_overhang_speed").then(|| {
                ["overhang_1_4_speed", "overhang_2_4_speed", "overhang_3_4_speed", "overhang_4_4_speed", "bridge_speed"]
                    .map(|k| num(cfg, k))
            }),
            extra_perimeters_on_overhangs: flag(cfg, "extra_perimeters_on_overhangs"),
            overhang_reverse: flag(cfg, "overhang_reverse")
                .then(|| (num(cfg, "overhang_reverse_threshold") / 100.0).max(0.0)),
            printable_overhangs: flag(cfg, "make_overhang_printable").then(|| {
                (
                    num(cfg, "make_overhang_printable_angle").clamp(0.0, 90.0),
                    num(cfg, "make_overhang_printable_hole_size").max(0.0),
                )
            }),
            short_bridge: flag(cfg, "short_overhang_bridge")
                .then(|| (num(cfg, "short_overhang_bridge_max_length"), num(cfg, "bridge_speed")))
                .filter(|b| b.0 > 0.0),
            curled_slowdown: flag(cfg, "slowdown_for_curled_perimeters"),
            inner_first_on_overhang: flag(cfg, "overhang_inner_walls_first"),
            ceiling_teardrop: flag(cfg, "ceiling_teardrop")
                .then(|| num(cfg, "ceiling_teardrop_max_depth"))
                .filter(|d| *d > 0.0),
            one_wall_top: flag(cfg, "only_one_wall_top").then(|| {
                let w = num(cfg, "min_width_top_surface");
                if w > 0.0 { w } else { 3.0 * inner_w }
            }),
            fuzzy: fuzzy_kind.map(|kind| FuzzyParams {
                kind,
                thickness: num(cfg, "fuzzy_skin_thickness").max(0.0),
                point_distance: num(cfg, "fuzzy_skin_point_distance").max(0.05),
            }),
            arachne: (text(cfg, "wall_generator") == "arachne").then(|| arachne_params(cfg)),
        }
    }
}

/// Ustawienia Arachne; procenty średnicy dyszy jak w Orce (brak klucza = domyślne Orki).
fn arachne_params(cfg: &ResolvedConfig) -> crate::arachne::ArachneParams {
    let nozzle = Some(num(cfg, "nozzle_diameter")).filter(|d| *d > 0.0).unwrap_or(0.4);
    let pct = |key: &str, default: f64| cfg.f64(key).unwrap_or(default).max(0.0) / 100.0 * nozzle;
    crate::arachne::ArachneParams {
        nozzle,
        transition_angle: cfg.f64("wall_transition_angle").unwrap_or(10.0).clamp(1.0, 59.0),
        transition_length: pct("wall_transition_length", 100.0),
        filter_deviation: pct("wall_transition_filter_deviation", 25.0),
        distribution_count: cfg.f64("wall_distribution_count").unwrap_or(1.0).round().max(1.0) as usize,
        min_bead_width: pct("min_bead_width", 85.0).max(0.05 * nozzle),
        min_feature_size: pct("min_feature_size", 25.0),
        first_layer_min_bead_width: pct("initial_layer_min_bead_width", 85.0).max(0.05 * nozzle),
    }
}

/// Filamenty (indeksy od 0) poszczególnych typów linii.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Tools {
    /// Filament obiektu (ustawienie `extruder`).
    pub object: usize,
    pub wall: usize,
    pub sparse: usize,
    pub solid: usize,
    /// Podpory i ich warstwa styku (None = bieżący filament, bez zmiany).
    pub support: Option<usize>,
    pub support_interface: Option<usize>,
}

impl Tools {
    /// Filament typu linii (None = dowolny, bez zmiany narzędzia).
    pub fn for_role(&self, role: crate::toolpath::Role) -> Option<usize> {
        use crate::toolpath::Role::*;
        match role {
            OuterWall | InnerWall | GapFill => Some(self.wall),
            SparseInfill => Some(self.sparse),
            SolidInfill | TopSolidInfill | BridgeInfill | InternalBridgeInfill | Ironing => Some(self.solid),
            Support => self.support,
            SupportInterface => self.support_interface,
            Skirt | Brim | WipeTower => None,
        }
    }

    /// Indeksy ograniczone do liczby filamentów płyty; zwraca `true`, gdy trzeba było poprawić.
    pub fn clamp(&mut self, extruders: usize) -> bool {
        let last = extruders.max(1) - 1;
        let mut fixed = false;
        for t in [&mut self.object, &mut self.wall, &mut self.sparse, &mut self.solid] {
            if *t > last {
                *t = last;
                fixed = true;
            }
        }
        for t in [&mut self.support, &mut self.support_interface].into_iter().flatten() {
            if *t > last {
                *t = last;
                fixed = true;
            }
        }
        fixed
    }
}

/// Wieża czyszcząca.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TowerParams {
    /// Szerokość (X), mm.
    pub width: f64,
    pub brim: f64,
    /// Położenie lewego dolnego rogu (None = automatycznie).
    pub x: Option<f64>,
    pub y: Option<f64>,
    /// Ramming przed zmianą filamentu (jedna dysza, MMU) – pas na wieży; None = bez rammingu.
    pub ram: Option<RamParams>,
}

/// Gdzie wolno wypłukać dyszę po zmianie filamentu zamiast na wieży (Orca `flush_into_infill`,
/// `flush_into_support`, `flush_into_objects`; PrusaSlicer `wipe_into_infill`,
/// `wipe_into_objects`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FlushInto {
    /// Rzadkie wypełnienie obiektu (niewidoczne z zewnątrz).
    pub infill: bool,
    /// Podpory drukowane „bieżącym” filamentem (filament podpór / styku 0).
    pub support: bool,
    /// Cały obiekt (obiekt ofiarny – jego kolory się mieszają).
    pub objects: bool,
}

/// Jak drukarka płucze dyszę przy zmianie filamentu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PurgeMode {
    /// Jedna dysza, podajnik wielu filamentów (MMU, CFS, AMS bez firmware Bambu): całe płukanie
    /// na wieży (albo w wypełnieniu / obiektach).
    #[default]
    SingleNozzle,
    /// Bambu Lab (AMS): drukarka wypłukuje dyszę sama w G-code zmiany (`flush_length`), wieża
    /// dostaje tylko `prime_volume`.
    Bambu,
    /// Osobne dysze (IDEX, zmieniacz narzędzi): bez płukania koloru, tylko napełnienie dyszy
    /// (`prime_volume`) na wieży.
    MultiNozzle,
}

/// Objętości płukania przy zmianach filamentu (ustawienia płyty).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PurgeParams {
    pub mode: PurgeMode,
    /// Macierz objętości z → na [mm³] (`flush_volumes_matrix`, wierszami: wiersz = filament
    /// poprzedni) o boku `side`; pusta = brak macierzy.
    pub matrix: Vec<f64>,
    pub side: usize,
    /// Mnożnik macierzy (`flush_multiplier`).
    pub multiplier: f64,
    /// Objętość bez macierzy, a przy osobnych dyszach i Bambu – napełnienie na wieży [mm³].
    pub prime_volume: f64,
    /// Najmniejsze płukanie na wieży przed płukaniem w wypełnienie / obiekty, każdego filamentu
    /// (`filament_minimal_purge_on_wipe_tower`) [mm³].
    pub minimal: Vec<f64>,
    /// Filamenty rozpuszczalne (nie są płukane w obiekty i nic nie jest w nie płukane).
    pub soluble: Vec<bool>,
    /// Mnożnik przepływu każdego filamentu (`filament_flow_ratio`) – objętość wypłukana
    /// w obiekty liczona tak, jak ją wytłoczy generator G-code.
    pub flow_ratio: Vec<f64>,
    /// Macierz z ustawień nie pasuje do liczby filamentów (ostrzeżenie, użyta `prime_volume`).
    pub matrix_bad: bool,
}

impl PurgeParams {
    pub fn from_config(cfg: &ResolvedConfig) -> PurgeParams {
        let n = cfg.extruders.max(1);
        let mode = if text(cfg, "gcode_flavor") == "bambu" {
            PurgeMode::Bambu
        } else if flag(cfg, "single_extruder_multi_material") {
            PurgeMode::SingleNozzle
        } else {
            PurgeMode::MultiNozzle
        };
        let raw = text(cfg, "flush_volumes_matrix");
        let (matrix, side) = parse_matrix(&raw);
        // Macierz innego rozmiaru niż lista filamentów (np. po usunięciu filamentu) nie pasuje
        // do numerów filamentów – zamiast niej `prime_volume`. Osobne dysze jej nie używają.
        let matrix_bad = mode != PurgeMode::MultiNozzle && !raw.trim().is_empty() && side != n;
        let f = |k: &str, e: usize| cfg.get_for(k, e).and_then(|r| r.value.as_f64()).unwrap_or(0.0);
        PurgeParams {
            mode,
            matrix: if matrix_bad { Vec::new() } else { matrix },
            side: if matrix_bad { 0 } else { side },
            multiplier: cfg.f64("flush_multiplier").unwrap_or(1.0).max(0.0),
            prime_volume: num(cfg, "prime_volume").max(0.0),
            minimal: (0..n).map(|e| f("filament_minimal_purge_on_wipe_tower", e).max(0.0)).collect(),
            soluble: (0..n).map(|e| soluble(cfg, e)).collect(),
            flow_ratio: (0..n).map(|e| Some(f("filament_flow_ratio", e)).filter(|&v| v > 0.0).unwrap_or(1.0)).collect(),
            matrix_bad,
        }
    }

    /// Objętość płukania przy zmianie `from` → `to` [mm³]: z macierzy razy mnożnik, bez
    /// macierzy `prime_volume` (jak Orca `flush_volumes_matrix` × `flush_multiplier`).
    pub fn flush_volume(&self, from: usize, to: usize) -> f64 {
        if from == to {
            return 0.0;
        }
        if self.side > from.max(to) {
            return self.matrix[from * self.side + to].max(0.0) * self.multiplier;
        }
        self.prime_volume
    }

    pub fn minimal_for(&self, e: usize) -> f64 {
        self.minimal.get(e).copied().unwrap_or(0.0)
    }

    pub fn is_soluble(&self, e: usize) -> bool {
        self.soluble.get(e).copied().unwrap_or(false)
    }

    pub fn flow_ratio_for(&self, e: usize) -> f64 {
        self.flow_ratio.get(e).copied().unwrap_or(1.0)
    }
}

/// Macierz z tekstu (liczby rozdzielone przecinkami, średnikami albo spacjami): wartości i bok
/// macierzy kwadratowej; `(pusta, 0)`, gdy tekst nie jest macierzą kwadratową liczb.
pub fn parse_matrix(text: &str) -> (Vec<f64>, usize) {
    let vals: Option<Vec<f64>> = text
        .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .filter(|w| !w.is_empty())
        .map(|w| w.parse::<f64>().ok().filter(|v| v.is_finite()))
        .collect();
    let Some(vals) = vals else { return (Vec::new(), 0) };
    let side = (vals.len() as f64).sqrt().round() as usize;
    if side == 0 || side * side != vals.len() {
        return (Vec::new(), 0);
    }
    (vals, side)
}

/// Pas rammingu na wieży: szerokość linii i odstęp rzędów [mm], największa objętość
/// rammingu filamentów [mm³] (długość pasa wynika z objętości).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RamParams {
    pub width: f64,
    pub step: f64,
    pub volume: f64,
}

/// Profil rammingu filamentu z `filament_ramming_parameters` PrusaSlicera: szerokość linii
/// i odstęp rzędów w % (linii wieży), potem prędkości objętościowe [mm³/s] dla kolejnych
/// odcinków po 0,25 s; część po `|` (punkty wykresu edytora) jest pomijana.
#[derive(Debug, Clone, PartialEq)]
pub struct RammingProfile {
    pub width_pct: f64,
    pub step_pct: f64,
    pub speeds: Vec<f64>,
}

/// Czas jednego odcinka rammingu [s] (jak w PrusaSlicerze).
pub const RAMMING_STEP_S: f64 = 0.25;

impl RammingProfile {
    pub fn parse(text: &str) -> Option<RammingProfile> {
        let head = text.split('|').next()?;
        let nums: Vec<f64> = head.split_whitespace().map_while(|w| w.parse::<f64>().ok()).collect();
        if nums.len() < 2 {
            return None;
        }
        let speeds: Vec<f64> = nums[2..].iter().map(|v| v.max(0.0)).collect();
        Some(RammingProfile { width_pct: nums[0].max(1.0), step_pct: nums[1].max(1.0), speeds })
    }

    /// Objętość rammingu [mm³].
    pub fn volume(&self) -> f64 {
        self.speeds.iter().sum::<f64>() * RAMMING_STEP_S
    }
}

/// Pas rammingu wspólny dla wszystkich filamentów (szerokość linii `lw` wieży): najszerszy
/// i najrzadszy z profili, długość z największej objętości – ramming każdego filamentu
/// (wyciskany linią szerokości pasa) mieści się w całości.
pub fn ram_lane_params(lw: f64, profiles: impl IntoIterator<Item = RammingProfile>) -> Option<RamParams> {
    profiles.into_iter().fold(None, |acc: Option<RamParams>, r| {
        let width = lw * r.width_pct / 100.0;
        let lane = RamParams { width, step: width * r.step_pct / 100.0, volume: r.volume() };
        Some(match acc {
            None => lane,
            Some(a) => RamParams {
                width: a.width.max(lane.width),
                step: a.step.max(lane.step),
                volume: a.volume.max(lane.volume),
            },
        })
    })
}

/// Czy przed zmianą filamentu jest ramming: jedna dysza dla wielu filamentów, włączony
/// `enable_filament_ramming` i nie Bambu (AMS tnie i przepłukuje filament sam).
pub fn ramming_enabled(cfg: &ResolvedConfig) -> bool {
    flag(cfg, "single_extruder_multi_material")
        && flag(cfg, "enable_filament_ramming")
        && text(cfg, "gcode_flavor") != "bambu"
        && cfg.extruders > 1
}

/// Profil rammingu filamentu `e` (None = brak rammingu dla niego).
pub fn ramming_profile(cfg: &ResolvedConfig, e: usize) -> Option<RammingProfile> {
    let t = cfg.get_for("filament_ramming_parameters", e).and_then(|r| r.value.as_str().map(str::to_string))?;
    RammingProfile::parse(&t).filter(|p| p.volume() > 0.0)
}

/// Mosty.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BridgeParams {
    /// Jak daleko linie mostu wchodzą na podparcie po obu stronach [mm].
    pub anchor: f64,
    /// Stały kierunek linii mostów [°] (None = wybierany automatycznie).
    pub angle: Option<f64>,
    /// Gęstość linii mostu zewnętrznego (0..1, 1 = linie stykają się).
    pub density: f64,
    /// Gęstość linii mostu wewnętrznego (nad rzadkim wypełnieniem).
    pub internal_density: f64,
}

impl Default for BridgeParams {
    fn default() -> Self {
        BridgeParams { anchor: 2.0, angle: None, density: 1.0, internal_density: 1.0 }
    }
}

/// Ustawienia podpór (None = wyłączone). `Default` – podpory „snug” bez dodatków
/// (dla testów; konfiguracja zawsze ustawia wszystkie pola).
#[derive(Debug, Clone, Default)]
pub struct SupportParams {
    /// stopnie od poziomu: powierzchnie bardziej płaskie dostają podpory; 0 = próg z nakładania
    /// (`overlap`, Orca `support_threshold_overlap`)
    pub threshold_angle: f64,
    /// Część szerokości linii, która musi leżeć na warstwie niżej, gdy `threshold_angle` = 0.
    pub overlap: f64,
    /// Bez wykrywania nawisów – tylko pomalowane wymuszenia.
    pub manual_only: bool,
    pub plate_only: bool,
    pub top_z: f64,
    pub bottom_z: f64,
    pub xy_distance: f64,
    /// Odstęp XY od modelu na pierwszej warstwie (`support_object_first_layer_gap`).
    pub first_layer_gap: Option<f64>,
    /// odstęp między liniami (krawędź–krawędź)
    pub base_spacing: f64,
    pub interface_spacing: f64,
    pub interface_layers: usize,
    /// Warstwy styku nad modelem, na którym stoi podpora (`support_interface_bottom_layers`).
    pub bottom_interface_layers: usize,
    pub bottom_interface_spacing: f64,
    pub width: f64,
    pub style: SupportStyle,
    pub base_pattern: SupportBasePattern,
    pub interface_pattern: InterfacePattern,
    /// Górna warstwa styku obwiedziona pętlą (`support_interface_loop_pattern`).
    pub interface_loops: bool,
    /// Obrót wzoru podstawy [°] (`support_angle`).
    pub angle: f64,
    /// Poszerzenie podstawy zwykłych podpór [mm] (`support_expansion`, ujemne zwęża).
    pub expansion: f64,
    /// Bez podpór pod mostami (`bridge_no_support`).
    pub bridge_no_support: bool,
    /// Tylko krytyczne miejsca: wyspy bez podparcia i długie wysięgi (drzewa,
    /// `support_critical_regions_only`).
    pub critical_only: bool,
    /// Pomijanie drobnych nawisów (`support_remove_small_overhang`).
    pub remove_small: bool,
    /// Podpory pod wszystkim, co wystaje, na pierwszych N warstwach (`enforce_support_layers`).
    pub enforce_layers: usize,
    /// Pierwsza warstwa podpór na stole: gęstość (0..1) i poszerzenie [mm]
    /// (`raft_first_layer_density`, `raft_first_layer_expansion`).
    pub first_layer_density: f64,
    pub first_layer_expansion: f64,
    pub ironing: Option<SupportIroning>,
    /// Obwody wokół podstawy (`tree_support_wall_count`; 0 = automatycznie: drzewa 1, grube pnie
    /// 2, zwykłe podpory bez obwodu).
    pub wall_count: usize,
    pub tree: Option<TreeParams>,
}

/// Podpory drzewiaste.
#[derive(Debug, Clone, Default)]
pub struct TreeParams {
    pub style: TreeStyle,
    /// największe odchylenie gałęzi od pionu, stopnie
    pub branch_angle: f64,
    /// Preferowany kąt przy łączeniu gałęzi (organiczne, `tree_support_angle_slow`); 0 = jak
    /// `branch_angle`.
    pub angle_slow: f64,
    /// odstęp czubków pod nawisem, mm
    pub tip_distance: f64,
    pub tip_diameter: f64,
    pub max_diameter: f64,
    /// przyrost średnicy w dół, stopnie
    pub diameter_angle: f64,
    /// Brim pod pniami na stole [mm]; None = automatyczny (`tree_support_auto_brim`).
    pub brim_width: Option<f64>,
}

/// Odstęp osi sąsiednich linii o szerokości `w` i wysokości `h`
/// (model przekroju „prostokąt z półokrągłymi bokami”, jak w Slic3r).
/// Skala kompensująca skurcz: filament kurczy się do `shrink`% – model powiększamy 100/shrink.
fn shrink(cfg: &ResolvedConfig, key: &str) -> f64 {
    let s = num(cfg, key);
    if s > 1.0 { 100.0 / s } else { 1.0 }
}

pub fn spacing(w: f64, h: f64) -> f64 {
    w - h * (1.0 - PI / 4.0)
}

/// Ustawienia wpływające tylko na G-code (temperatura, PA, retrakcja, przepływ).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GcodeParams {
    pub nozzle_temperature: f64,
    pub pressure_advance: f64,
    pub retraction_length: f64,
    pub retraction_speed: f64,
    pub flow_ratio: f64,
}

impl GcodeParams {
    pub fn from_config(cfg: &ResolvedConfig) -> GcodeParams {
        GcodeParams {
            nozzle_temperature: num(cfg, "nozzle_temperature"),
            pressure_advance: num(cfg, "pressure_advance"),
            retraction_length: num(cfg, "retraction_length"),
            retraction_speed: num(cfg, "retraction_speed"),
            flow_ratio: num(cfg, "filament_flow_ratio"),
        }
    }
}

fn num(cfg: &ResolvedConfig, key: &str) -> f64 {
    cfg.f64(key).unwrap_or(0.0)
}

fn text(cfg: &ResolvedConfig, key: &str) -> String {
    cfg.get_for(key, 0).and_then(|r| r.value.as_str().map(str::to_string)).unwrap_or_default()
}

fn flag(cfg: &ResolvedConfig, key: &str) -> bool {
    cfg.get_for(key, 0).and_then(|r| r.value.as_bool()).unwrap_or(false)
}

impl Params {
    /// Filamenty typów linii z ustawień (bez ograniczenia do liczby filamentów).
    pub fn tools_from(cfg: &ResolvedConfig) -> Tools {
        let object = (num(cfg, "extruder").round() as i64 - 1).max(0) as usize;
        let pick = |k: &str| match num(cfg, k).round() as i64 {
            n if n >= 1 => (n - 1) as usize,
            _ => object,
        };
        let opt = |k: &str| match num(cfg, k).round() as i64 {
            n if n >= 1 => Some((n - 1) as usize),
            _ => None,
        };
        let support = opt("support_filament");
        // Rozpuszczalne podpory w całości: warstwa styku „0 = bieżący” też z filamentu
        // podpór – inaczej styk z modelem mógłby wypaść nierozpuszczalnym filamentem.
        let support_interface = opt("support_interface_filament").or(support.filter(|&s| soluble(cfg, s)));
        Tools {
            object,
            wall: pick("wall_filament"),
            sparse: pick("sparse_infill_filament"),
            solid: pick("solid_infill_filament"),
            support,
            support_interface,
        }
    }

    pub fn from_config(cfg: &ResolvedConfig) -> Params {
        let mut unsupported = Vec::new();
        let sparse_pattern = match text(cfg, "sparse_infill_pattern").as_str() {
            "lines" | "rectilinear" => SparsePattern::Lines,
            "concentric" => SparsePattern::Concentric,
            "grid" => SparsePattern::Grid,
            "cubic" => SparsePattern::Cubic,
            "gyroid" => SparsePattern::Gyroid,
            "honeycomb" => SparsePattern::Honeycomb,
            other => {
                unsupported.push(i18n::tr!("infill pattern `{pattern}` (`grid` used)", pattern = other));
                SparsePattern::Grid
            }
        };
        let solid = |key: &str| match text(cfg, key).as_str() {
            "concentric" => SolidPattern::Concentric,
            "monotonic_lines" => SolidPattern::MonotonicLines,
            "rectilinear" | "alignedrectilinear" | "zig-zag" => SolidPattern::Rectilinear,
            _ => SolidPattern::Lines,
        };
        let seam = match text(cfg, "seam_position").as_str() {
            "nearest" => Seam::Nearest,
            "rear" => Seam::Rear,
            "random" => Seam::Random,
            _ => Seam::Aligned,
        };
        let wall_sequence = match text(cfg, "wall_sequence").as_str() {
            "outer_inner" => WallSequence::OuterInner,
            "inner_outer" => WallSequence::InnerOuter,
            "inner_outer_inner" => WallSequence::InnerOuterInner,
            other => {
                unsupported.push(i18n::tr!("wall order `{order}` (`inner_outer` used)", order = other));
                WallSequence::InnerOuter
            }
        };
        let brim = match text(cfg, "brim_type").as_str() {
            "outer" => Brim::Outer,
            "inner" => Brim::Inner,
            "both" => Brim::Both,
            "ears" => Brim::Ears,
            _ => Brim::None,
        };
        let support = flag(cfg, "enable_support").then(|| support_params(cfg));
        let ironing = match text(cfg, "ironing_type").as_str() {
            "top" => Some(Ironing::Top),
            "topmost" => Some(Ironing::Topmost),
            "all" => Some(Ironing::All),
            _ => None,
        }
        .map(|kind| IroningParams { kind, spacing: num(cfg, "ironing_spacing").max(0.02) });
        if text(cfg, "print_sequence") == "by_object" {
            unsupported.push(i18n::tr!("sequential printing (object by object)"));
        }
        // Brak klucza w starszych presetach = wartości domyślne.
        let pct = |key: &str, default: f64| cfg.f64(key).map(|v| (v / 100.0).clamp(0.05, 1.0)).unwrap_or(default);
        let bridge = BridgeParams {
            anchor: cfg.f64("bridge_anchor").unwrap_or(2.0).max(0.0),
            angle: cfg.f64("bridge_angle").filter(|a| a.abs() > 1e-9),
            density: pct("bridge_density", 1.0),
            internal_density: pct("internal_bridge_density", 1.0),
        };
        // Kotwice rzadkiego wypełnienia: „mm” albo „%” odstępu linii (domyślne jak w Orce).
        let mut anchor_len = |key: &str, default: (f64, bool)| {
            let t = text(cfg, key);
            if t.trim().is_empty() {
                return default;
            }
            crate::anchor::parse_length(&t).unwrap_or_else(|| {
                unsupported.push(i18n::tr!(
                    "`{key}` = `{value}` is not a length in mm or % (default used)",
                    key = key,
                    value = t
                ));
                default
            })
        };
        let infill_anchor = anchor_len("infill_anchor", (400.0, true));
        let infill_anchor_max = anchor_len("infill_anchor_max", (20.0, false));

        Params {
            layer_height: num(cfg, "layer_height"),
            first_layer_height: num(cfg, "initial_layer_height"),
            first_layer_width: num(cfg, "initial_layer_line_width"),
            outer_wall_width: num(cfg, "outer_wall_line_width"),
            inner_wall_width: num(cfg, "inner_wall_line_width"),
            infill_width: num(cfg, "infill_line_width"),
            solid_width: num(cfg, "internal_solid_infill_line_width"),
            top_width: num(cfg, "top_surface_line_width"),
            wall_loops: num(cfg, "wall_loops").max(0.0) as usize,
            wall_sequence,
            top_layers: num(cfg, "top_shell_layers").max(0.0) as usize,
            bottom_layers: num(cfg, "bottom_shell_layers").max(0.0) as usize,
            sparse_density: (num(cfg, "sparse_infill_density") / 100.0).clamp(0.0, 1.0),
            sparse_pattern,
            top_pattern: solid("top_surface_pattern"),
            bottom_pattern: solid("bottom_surface_pattern"),
            infill_angle: num(cfg, "infill_direction"),
            infill_overlap: (num(cfg, "infill_wall_overlap") / 100.0).clamp(0.0, 1.0),
            infill_anchor,
            infill_anchor_max,
            seam,
            resolution: num(cfg, "resolution"),
            elephant_foot: num(cfg, "elephant_foot_compensation"),
            polyhole: flag(cfg, "hole_to_polyhole").then(|| {
                let (threshold, percent) =
                    crate::polyhole::PolyholeParams::parse_threshold(&text(cfg, "hole_to_polyhole_threshold"));
                crate::polyhole::PolyholeParams {
                    threshold,
                    percent,
                    twisted: flag(cfg, "hole_to_polyhole_twisted"),
                    nozzle: num(cfg, "nozzle_diameter"),
                }
            }),
            shrink_xy: shrink(cfg, "filament_shrink"),
            shrink_z: shrink(cfg, "filament_shrinkage_compensation_z"),
            contour_comp: num(cfg, "xy_contour_compensation"),
            hole_comp: num(cfg, "xy_hole_compensation"),
            roof_raise: num(cfg, "horizontal_hole_compensation").max(0.0),
            skirt_loops: num(cfg, "skirt_loops").max(0.0) as usize,
            skirt_distance: num(cfg, "skirt_distance"),
            brim,
            brim_width: num(cfg, "brim_width"),
            adhesion: adhesion(cfg),
            bed_x: num(cfg, "bed_size_x"),
            bed_y: num(cfg, "bed_size_y"),
            bed_center_origin: text(cfg, "bed_origin") == "center",
            bed_circle: text(cfg, "bed_shape") == "circle",
            max_height: num(cfg, "max_print_height"),
            support,
            bridge,
            brick_layers: flag(cfg, "brick_layers"),
            spiral: flag(cfg, "spiral_mode"),
            gcode: GcodeParams::from_config(cfg),
            travel: crate::travel::TravelOpts {
                reduce_retraction: flag(cfg, "reduce_infill_retraction"),
                avoid_walls: flag(cfg, "reduce_crossing_wall"),
                max_detour_mm: num(cfg, "max_travel_detour_distance"),
                max_detour_percent: num(cfg, "max_travel_detour_percent"),
            },
            thin_walls: flag(cfg, "detect_thin_wall"),
            gap_fill: flag(cfg, "gap_fill"),
            adaptive: flag(cfg, "adaptive_layer_height").then(|| crate::adaptive::AdaptiveParams {
                quality: num(cfg, "adaptive_layer_quality") / 100.0,
                min_height: num(cfg, "min_layer_height"),
                max_height: num(cfg, "max_layer_height"),
            }),
            ironing,
            extruders: cfg.extruders.max(1),
            tools: Params::tools_from(cfg),
            tower: flag(cfg, "enable_prime_tower").then(|| {
                let pos = |k: &str| Some(num(cfg, k)).filter(|v| *v >= 0.0);
                TowerParams {
                    width: num(cfg, "prime_tower_width").max(5.0),
                    brim: num(cfg, "prime_tower_brim_width").max(0.0),
                    x: pos("wipe_tower_x"),
                    y: pos("wipe_tower_y"),
                    ram: if ramming_enabled(cfg) {
                        let lw = num(cfg, "infill_line_width").max(0.1);
                        ram_lane_params(lw, (0..cfg.extruders).filter_map(|e| ramming_profile(cfg, e)))
                    } else {
                        None
                    },
                }
            }),
            purge: PurgeParams::from_config(cfg),
            flush_into: FlushInto {
                infill: flag(cfg, "flush_into_infill"),
                support: flag(cfg, "flush_into_support"),
                objects: flag(cfg, "flush_into_objects"),
            },
            interlock: flag(cfg, "interlocking_beam").then(|| crate::interlock::InterlockParams {
                beam_width: num(cfg, "interlocking_beam_width").max(0.1),
                orientation: num(cfg, "interlocking_orientation"),
                beam_layers: (num(cfg, "interlocking_beam_layer_count").round() as i64).max(1) as usize,
                depth: (num(cfg, "interlocking_depth").round() as i64).max(1) as usize,
                avoidance: (num(cfg, "interlocking_boundary_avoidance").round() as i64).max(0) as usize,
            }),
            mmu: crate::mmu::MmuParams {
                max_width: num(cfg, "mmu_segmented_region_max_width").max(0.0),
                interlocking_depth: num(cfg, "mmu_segmented_region_interlocking_depth").max(0.0),
            },
            infill_opts: {
                let nozzle = num(cfg, "nozzle_diameter");
                let max_h = num(cfg, "infill_combination_max_layer_height");
                // 0 = automatycznie (średnica dyszy, jak w Orce); nigdy więcej niż średnica dyszy.
                let max_h = if max_h > 0.0 { max_h } else { nozzle };
                let max_h = if nozzle > 0.0 { max_h.min(nozzle) } else { max_h };
                InfillOpts {
                    ensure_vertical_shells: flag(cfg, "ensure_vertical_shell_thickness"),
                    gradual_steps: (num(cfg, "gradual_infill_steps").max(0.0) as usize).min(5),
                    gradual_step_height: num(cfg, "gradual_infill_step_height").max(0.0),
                    solid_threshold_area: num(cfg, "solid_infill_threshold_area").max(0.0),
                    combine_max_height: flag(cfg, "infill_combination").then_some(max_h).filter(|h| *h > 0.0),
                    top_shell_thickness: num(cfg, "top_shell_thickness").max(0.0),
                    bottom_shell_thickness: num(cfg, "bottom_shell_thickness").max(0.0),
                }
            },
            walls_ext: WallFeatures::from_config(cfg),
            unsupported,
        }
    }
}

/// Skirt, brim, osłona i tratwa z konfiguracji (brak klucza w starszych presetach = wartości
/// domyślne Orca).
fn adhesion(cfg: &ResolvedConfig) -> Adhesion {
    let d = Adhesion::default();
    let f = |key: &str, default: f64| cfg.f64(key).unwrap_or(default);
    let on = |key: &str, default: bool| cfg.get_for(key, 0).and_then(|r| r.value.as_bool()).unwrap_or(default);
    let filament = f("filament_diameter", 1.75).max(0.1);
    let layers = f("raft_layers", 0.0).max(0.0) as usize;
    let raft = (layers > 0).then(|| {
        let sp = support_params(cfg);
        let nozzle = Some(num(cfg, "nozzle_diameter")).filter(|d| *d > 0.0).unwrap_or(0.4);
        let layer_height = num(cfg, "layer_height");
        // Odstęp znika przy styku bez odstępu Z (np. rozpuszczalny) – Orca `zero_gap_interface_raft`.
        let gap = f("raft_contact_distance", 0.1).max(0.0);
        let thick = layer_height.max(0.75 * nozzle);
        RaftParams {
            layers,
            contact_distance: if sp.top_z <= 0.0 { 0.0 } else { gap },
            expansion: f("raft_expansion", 1.5).max(0.0),
            first_layer_density: sp.first_layer_density,
            first_layer_expansion: sp.first_layer_expansion,
            layer_height: thick,
        }
    });
    Adhesion {
        skirt_height: f("skirt_height", 1.0).max(1.0) as usize,
        draft_shield: text(cfg, "draft_shield") == "enabled",
        single_loop: on("single_loop_draft_shield", false),
        min_skirt_length: f("min_skirt_length", 0.0).max(0.0),
        skirt_per_object: text(cfg, "skirt_type") == "perobject",
        skirt_start_angle: f("skirt_start_angle", d.skirt_start_angle),
        filament_area: PI * filament * filament / 4.0,
        brim_gap: f("brim_object_gap", 0.0).max(0.0),
        ears_max_angle: f("brim_ears_max_angle", d.ears_max_angle),
        ears_detection_length: f("brim_ears_detection_length", d.ears_detection_length).max(0.0),
        brim_efc_outline: on("brim_use_efc_outline", false),
        raft,
    }
}

/// Ustawienia podpór z konfiguracji (także gdy podpory są wyłączone – dla malowania).
///
/// Rozpuszczalna warstwa styku (`filament_soluble` filamentu styku podpór) dotyka modelu bez
/// odstępu: odstęp Z od góry 0 i pełna (bez przerw) warstwa styku, jak zalecenie Orca przy
/// filamencie podporowym w styku (`ConfigManipulation`: „0 top z distance, 0 interface
/// spacing”) i `soluble_interface` w PrusaSlicerze / Orca (`SlicingParameters`). Odstęp od dołu
/// znika tylko wtedy, gdy rozpuszczalne są też same podpory (inaczej podstawa podpór stopiłaby
/// się z górną powierzchnią modelu, na której stoi).
pub fn support_params(cfg: &ResolvedConfig) -> SupportParams {
    let mut sp = support_params_raw(cfg);
    let (base, interface) = soluble_support(cfg);
    if interface {
        sp.top_z = 0.0;
        sp.interface_spacing = 0.0;
        sp.bottom_interface_spacing = 0.0;
    }
    if base && interface {
        sp.bottom_z = 0.0;
    }
    // Prasowany styk jest pełny (Orca `SupportParameters`: odstęp linii styku 0 przy prasowaniu).
    if sp.ironing.is_some() {
        sp.interface_spacing = 0.0;
    }
    // Wzór „auto”: przy styku bez odstępu koncentryczny, inaczej linie (Orca).
    if matches!(text(cfg, "support_interface_pattern").as_str(), "auto" | "") && sp.top_z <= 0.0 {
        sp.interface_pattern = InterfacePattern::Concentric;
    }
    sp
}

/// Czy filament `e` (od 0) jest rozpuszczalny.
pub fn soluble(cfg: &ResolvedConfig, e: usize) -> bool {
    let e = e.min(cfg.extruders.max(1) - 1);
    cfg.get_for("filament_soluble", e).and_then(|r| r.value.as_bool()).unwrap_or(false)
}

/// Czy podpory (podstawa) i ich warstwa styku są drukowane filamentem rozpuszczalnym
/// (filament ponad liczbę filamentów – ostatni, jak przy cięciu).
pub fn soluble_support(cfg: &ResolvedConfig) -> (bool, bool) {
    let mut tools = Params::tools_from(cfg);
    tools.clamp(cfg.extruders.max(1));
    let base = tools.support.is_some_and(|s| soluble(cfg, s));
    let interface = tools.support_interface.is_some_and(|s| soluble(cfg, s));
    (base, interface)
}

/// Mnożnik linii prasowania styku podpór względem przepływu prasowania obiektu (G-code mnoży
/// linie prasowania przez `ironing_flow`), tak by wynik był `support_flow` [%] linii styku.
pub(crate) fn support_ironing_multiplier(support_flow: f64, ironing_flow: f64) -> f64 {
    support_flow.clamp(0.0, 100.0) / ironing_flow.max(1e-6)
}

fn support_params_raw(cfg: &ResolvedConfig) -> SupportParams {
    let is_tree = text(cfg, "support_type") == "tree";
    let style = text(cfg, "support_style");
    let tree_style = match style.as_str() {
        "tree_slim" => TreeStyle::Slim,
        "tree_strong" => TreeStyle::Strong,
        "tree_hybrid" => TreeStyle::Hybrid,
        // „default” (i style zwykłych podpór przy drzewach) – organiczne, jak w Orca.
        _ => TreeStyle::Organic,
    };
    let base_pattern = match text(cfg, "support_base_pattern").as_str() {
        "rectilinear-grid" => SupportBasePattern::RectilinearGrid,
        "honeycomb" => SupportBasePattern::Honeycomb,
        "hollow" => SupportBasePattern::Hollow,
        // Domyślny: drzewa puste w środku (poza hybrydowymi), zwykłe – linie (Orca).
        "default" | "" if is_tree && tree_style != TreeStyle::Hybrid => SupportBasePattern::Hollow,
        // Lightning nie jest obsługiwany – linie (jak Orca dla zwykłych podpór).
        _ => SupportBasePattern::Rectilinear,
    };
    let interface_pattern = match text(cfg, "support_interface_pattern").as_str() {
        "concentric" | "spiralinset" => InterfacePattern::Concentric,
        "rectilinear_interlaced" => InterfacePattern::Interlaced,
        "grid" => InterfacePattern::Grid,
        _ => InterfacePattern::Rectilinear,
    };
    let interface_layers = num(cfg, "support_interface_layers").max(0.0) as usize;
    // -1 = jak górne (Orca `support_interface_bottom_layers`).
    let bottom = num(cfg, "support_interface_bottom_layers");
    let bottom_interface_layers = if bottom < 0.0 { interface_layers } else { bottom as usize };
    let mut threshold = num(cfg, "support_threshold_angle");
    if is_tree && threshold <= 0.0 {
        // Orca: drzewa przy progu 0° używają 30°.
        threshold = 30.0;
    }
    let organic = is_tree && tree_style == TreeStyle::Organic;
    // Gęstość czubków organicznych (Orca `TreeSupport3D`): linie co `branch_distance_organic`,
    // czubki na nich co szerokość linii / `tree_support_top_rate`. Orca łączy tak gęste czubki
    // w kilka pni przez obszary wpływu; nasze prostsze drzewa zaczynają od rzadszej siatki
    // (`tree_support_branch_distance`), skalowanej tak, by liczba czubków na mm² zmieniała się
    // jak w Orca względem ustawień domyślnych (linia 0,45 mm, 30%, 1 mm).
    let width = num(cfg, "support_line_width");
    let base_distance = num(cfg, "tree_support_branch_distance").max(0.5);
    let tip_distance = if organic {
        let along = width.max(0.1) * 100.0 / cfg.f64("tree_support_top_rate").unwrap_or(30.0).max(5.0);
        let across = cfg.f64("tree_support_branch_distance_organic").unwrap_or(1.0).max(0.5);
        (base_distance * (along * across / 1.5).sqrt()).clamp(1.0, 50.0)
    } else {
        base_distance
    };
    SupportParams {
        threshold_angle: threshold,
        overlap: (cfg.f64("support_threshold_overlap").unwrap_or(50.0) / 100.0).clamp(0.0, 1.0),
        manual_only: false,
        plate_only: flag(cfg, "support_on_build_plate_only"),
        top_z: num(cfg, "support_top_z_distance").max(0.0),
        bottom_z: num(cfg, "support_bottom_z_distance").max(0.0),
        xy_distance: num(cfg, "support_object_xy_distance").max(0.0),
        first_layer_gap: cfg.f64("support_object_first_layer_gap").map(|g| g.max(0.0)),
        base_spacing: num(cfg, "support_base_pattern_spacing").max(0.0),
        interface_spacing: num(cfg, "support_interface_spacing").max(0.0),
        interface_layers,
        bottom_interface_layers,
        bottom_interface_spacing: cfg.f64("support_bottom_interface_spacing").unwrap_or(0.5).max(0.0),
        width,
        style: if style == "snug" { SupportStyle::Snug } else { SupportStyle::Grid },
        base_pattern,
        interface_pattern,
        interface_loops: flag(cfg, "support_interface_loop_pattern"),
        angle: num(cfg, "support_angle"),
        expansion: num(cfg, "support_expansion"),
        bridge_no_support: flag(cfg, "bridge_no_support"),
        critical_only: is_tree && flag(cfg, "support_critical_regions_only"),
        remove_small: cfg.get_for("support_remove_small_overhang", 0).and_then(|r| r.value.as_bool()).unwrap_or(true),
        enforce_layers: num(cfg, "enforce_support_layers").max(0.0) as usize,
        first_layer_density: (cfg.f64("raft_first_layer_density").unwrap_or(90.0) / 100.0).clamp(0.1, 1.0),
        first_layer_expansion: cfg.f64("raft_first_layer_expansion").unwrap_or(2.0).max(0.0),
        wall_count: num(cfg, "tree_support_wall_count").clamp(0.0, 2.0) as usize,
        ironing: flag(cfg, "support_ironing").then(|| SupportIroning {
            spacing: cfg.f64("support_ironing_spacing").unwrap_or(0.1).max(0.02),
            // Względem przepływu prasowania obiektu (`ironing_flow`), którym G-code mnoży linie
            // prasowania – wynik to `support_ironing_flow` przepływu linii styku (dokładnie dla
            // każdej dodatniej wartości `ironing_flow`, także poniżej 1%).
            flow: support_ironing_multiplier(
                cfg.f64("support_ironing_flow").unwrap_or(10.0),
                cfg.f64("ironing_flow").unwrap_or(10.0),
            ),
            concentric: text(cfg, "support_ironing_pattern") == "concentric",
        }),
        tree: is_tree.then(|| {
            let f = |key: &str, default: f64| cfg.f64(key).unwrap_or(default);
            let max_diameter = num(cfg, "tree_support_branch_diameter");
            TreeParams {
                style: tree_style,
                branch_angle: if organic {
                    f("tree_support_branch_angle_organic", 40.0)
                } else {
                    num(cfg, "tree_support_branch_angle")
                },
                angle_slow: if organic { f("tree_support_angle_slow", 25.0) } else { 0.0 },
                tip_distance,
                tip_diameter: num(cfg, "tree_support_tip_diameter").max(0.1),
                // Organiczne: średnica rośnie z kątem przyrostu od `branch_diameter_organic`;
                // ograniczenie, żeby pnie nie rosły bez końca.
                max_diameter: if organic {
                    (5.0 * f("tree_support_branch_diameter_organic", 2.0)).max(max_diameter)
                } else {
                    max_diameter
                },
                diameter_angle: num(cfg, "tree_support_branch_diameter_angle"),
                brim_width: (!cfg.get_for("tree_support_auto_brim", 0).and_then(|r| r.value.as_bool()).unwrap_or(true))
                    .then(|| f("tree_support_brim_width", 3.0).max(0.0)),
            }
        }),
    }
}
