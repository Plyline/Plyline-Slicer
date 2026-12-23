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
    /// Linie jak `Lines`, siatka linii stała w całym obiekcie (Orca `zigzag`).
    ZigZag,
    /// Zygzak przesuwany co warstwę o `infill_shift_step` (Orca `crosszag`).
    CrossZag,
    /// Skóra (crosszag) przy ścianach i szkielet (zygzak) w środku (Orca `lockedzag`).
    LockedZag,
    /// Dwie rodziny linii jednego kierunku, przesuwane z wysokością pod kątami
    /// `lateral_lattice_angle_1/2` (Orca `lateral-lattice`).
    LateralLattice,
    /// Plaster miodu w przekroju pionowym, ściany pod kątem `infill_overhang_angle`
    /// (Orca `lateral-honeycomb`).
    LateralHoneycomb,
    /// Drzewka podpierające tylko górne powierzchnie (Orca / Cura `lightning`).
    Lightning,
}

/// Skóra i szkielet wzoru `lockedzag` (Orca `skin_infill_*`, `skeleton_infill_*`,
/// `infill_lock_depth`); szerokości [mm], gęstości 0..1, głębokości [mm].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LockedZag {
    pub skin_width: f64,
    pub skeleton_width: f64,
    pub skin_density: f64,
    pub skeleton_density: f64,
    pub skin_depth: f64,
    pub lock_depth: f64,
}

/// Ustawienia rzadkiego wypełnienia z OrcaSlicera (wzory zygzak, boczne, błyskawica).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PatternOpts {
    /// Liczba równoległych linii zamiast jednej (`fill_multiline`), co najmniej 1.
    pub multiline: usize,
    /// Przesunięcie linii crosszag / skóry lockedzag na każdą parę warstw (`infill_shift_step`) [mm].
    pub shift_step: f64,
    /// Wzór lustrzany względem osi Y przez środek obiektu (`symmetric_infill_y_axis`).
    pub symmetric_y: bool,
    pub locked: LockedZag,
    /// Kąty rodzin linii `lateral-lattice` od pionu (`lateral_lattice_angle_1/2`) [°].
    pub lateral_angles: (f64, f64),
    /// Kąt pochylonych ścian `lateral-honeycomb` (`infill_overhang_angle`) [°].
    pub overhang_angle: f64,
    /// Błyskawica: kąty nawisu, przycinania i prostowania gałęzi (`lightning_*_angle`) [°].
    pub lightning_angles: (f64, f64, f64),
}

impl Default for PatternOpts {
    /// Domyślne wartości Orki.
    fn default() -> Self {
        PatternOpts {
            multiline: 1,
            shift_step: 0.4,
            symmetric_y: false,
            locked: LockedZag {
                skin_width: 0.4,
                skeleton_width: 0.4,
                skin_density: 0.25,
                skeleton_density: 0.25,
                skin_depth: 2.0,
                lock_depth: 1.0,
            },
            lateral_angles: (-45.0, 45.0),
            overhang_angle: 60.0,
            lightning_angles: (45.0, 45.0, 45.0),
        }
    }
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
    /// Dodatkowe odsunięcie obszaru prasowania od krawędzi (`ironing_inset`) [mm].
    pub inset: f64,
    /// Kąt prasowania (`ironing_angle`) [°]: względem kierunku górnego wypełnienia warstwy,
    /// a przy `fixed` (`ironing_angle_fixed`) – bezwzględny.
    pub angle: f64,
    pub fixed: bool,
    /// Wzór `concentric` zamiast linii (`ironing_pattern`).
    pub concentric: bool,
}

/// Sekwencja kątów wypełnienia kolejnych warstw (Orca `solid_infill_rotate_template`,
/// `sparse_infill_rotate_template`): kąty bez znaku są bezwzględne, ze znakiem `+`/`-` dodają się
/// do poprzedniego; lista powtarza się cyklicznie, jeden element na warstwę.
#[derive(Debug, Clone, PartialEq)]
pub struct RotateTemplate {
    /// (kąt [°], względny)
    pub steps: Vec<(f64, bool)>,
}

impl RotateTemplate {
    /// Szablon z tekstu (`None` – pusty albo z niezrozumiałym elementem).
    pub fn parse(text: &str) -> Option<RotateTemplate> {
        let mut steps = Vec::new();
        for tok in text.split(|c: char| c == ',' || c.is_whitespace()).filter(|t| !t.is_empty()) {
            let relative = tok.starts_with('+') || tok.starts_with('-');
            let (body, pct) = match tok.strip_suffix('%') {
                Some(b) => (b, true),
                None => (tok, false),
            };
            let v: f64 = body.parse().ok().filter(|v: &f64| v.is_finite())?;
            steps.push((if pct { v * 3.6 } else { v }, relative));
        }
        (!steps.is_empty()).then_some(RotateTemplate { steps })
    }

    /// Kąt warstwy `li` [°] (pierwsza warstwa obiektu = 0).
    pub fn angle(&self, li: usize) -> f64 {
        let n = self.steps.len();
        if self.steps.iter().all(|s| !s.1) {
            return self.steps[li % n].0;
        }
        let mut a = 0.0;
        for k in 0..=li {
            let (v, rel) = self.steps[k % n];
            a = if rel { a + v } else { v };
        }
        a
    }
}

/// Filtr małych mostów wewnętrznych (Orca `dont_filter_internal_bridges`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BridgeFilter {
    /// Tylko mosty szersze niż trzy linie i większe niż kilka ich kwadratów (`disabled`).
    #[default]
    Filter,
    /// Słabszy filtr (`limited`).
    Limited,
    /// Bez filtra – każdy pas szerszy niż linia (`nofilter`).
    None,
}

/// Mostkowanie otworów z pogłębieniem (Orca `counterbore_hole_bridging`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Counterbore {
    #[default]
    None,
    /// `partiallybridge`: most nad pogłębieniem, otwór zostaje otwarty (bez obwodu na tej warstwie).
    Partial,
    /// `sacrificiallayer`: otwór zamknięty mostem (warstwa do przewiercenia).
    Sacrificial,
}

/// Druga warstwa mostów nad mostami (Orca `enable_extra_bridge_layer`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ExtraBridge {
    /// Nad mostami zewnętrznymi (nad pustką).
    pub external: bool,
    /// Nad mostami wewnętrznymi (nad rzadkim wypełnieniem), w poprzek pierwszej.
    pub internal: bool,
}

/// Dodatkowe pełne warstwy w rzadkim wypełnieniu (Orca `extra_solid_infills`): co `every`
/// warstw `count` kolejnych albo warstwy z listy (numerowane od 1).
#[derive(Debug, Clone, PartialEq)]
pub enum ExtraSolid {
    Every { every: usize, count: usize },
    Layers(Vec<usize>),
}

impl ExtraSolid {
    pub fn parse(text: &str) -> Option<ExtraSolid> {
        let t = text.trim();
        if t.is_empty() {
            return None;
        }
        if !t.contains(',') {
            let (n, k) = match t.split_once('#') {
                Some((n, k)) => (n.trim().parse().ok()?, k.trim().parse().ok()?),
                None => (t.parse().ok()?, 1),
            };
            return (n >= 1 && k >= 1).then_some(ExtraSolid::Every { every: n, count: k });
        }
        let list: Option<Vec<usize>> = t.split(',').map(|x| x.trim().parse().ok()).collect();
        list.filter(|l| !l.is_empty()).map(ExtraSolid::Layers)
    }

    /// Czy warstwa `li` (od 0) jest dodatkową pełną.
    pub fn is_solid(&self, li: usize) -> bool {
        let n = li + 1;
        match self {
            // N#K: K kolejnych pełnych warstw kończy każdy blok N warstw.
            ExtraSolid::Every { every, count } => {
                let r = n % every;
                if r == 0 { true } else { r + count.min(every) > *every }
            }
            ExtraSolid::Layers(l) => l.contains(&n),
        }
    }
}

/// Tryb tworzenia konturów z przekrojów (Orca `slicing_mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SlicingMode {
    #[default]
    Regular,
    /// Reguła parzysto-nieparzysta (np. modele 3DLabPrint z samoprzecinającymi się powłokami).
    EvenOdd,
    /// Wszystkie otwory zamknięte.
    CloseHoles,
}

/// Szczegóły ścian, wypełnienia i cięcia z OrcaSlicera (`Default` = zachowanie bez nich).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Details {
    /// Tylko jedna ściana na pierwszej warstwie (`only_one_wall_first_layer`).
    pub one_wall_first_layer: bool,
    /// Dodatkowa ściana co drugą warstwę (`alternate_extra_wall`).
    pub alternate_extra_wall: bool,
    /// Ściana zewnętrzna dokładnie na wymiarze (`precise_outer_wall`): odstęp do pierwszej
    /// wewnętrznej z szerokości linii, nie z odstępu linii (tylko kolejność inner/outer).
    pub precise_outer_wall: bool,
    /// Wypełnienie przed ścianami (`is_infill_first`).
    pub infill_first: bool,
    /// Szwy ścian wewnętrznych przesunięte o głębokość ściany (`staggered_inner_seams`).
    pub stagger_inner_seams: bool,
    /// Ściana zewnętrzna zaczyna się dojazdem od środka (`wipe_before_external_loop`):
    /// długość dojazdu [mm].
    pub wipe_before_outer: Option<f64>,
    /// Po ścianie zewnętrznej krótki ruch do środka (`wipe_on_loops`): średnica dyszy [mm].
    pub wipe_on_loops: Option<f64>,
    /// Linie wypełnienia szczelin krótsze niż to są pomijane (`filter_out_gap_fill`) [mm].
    pub gap_fill_min_length: f64,
    /// Kierunek pełnego wypełnienia (`solid_infill_direction`) [°]; `None` = `infill_direction`.
    pub solid_angle: Option<f64>,
    pub solid_template: Option<RotateTemplate>,
    pub sparse_template: Option<RotateTemplate>,
    /// Wzór wewnętrznego pełnego wypełnienia (`internal_solid_infill_pattern`); `None` = monotoniczny.
    pub internal_solid_pattern: Option<SolidPattern>,
    /// Zakładka górnych i dolnych powierzchni na ściany (`top_bottom_infill_wall_overlap`),
    /// 0..1; `None` = `infill_wall_overlap`.
    pub top_bottom_overlap: Option<f64>,
    /// Gęstość górnej / dolnej powierzchni (`top_surface_density`, `bottom_surface_density`) 0..1.
    pub top_density: Option<f64>,
    pub bottom_density: Option<f64>,
    /// Bez linii wzdłuż wąskich pasów pełnego wypełnienia (`detect_narrow_internal_solid_infill` = 0).
    pub no_narrow_solid: bool,
    pub bridge_filter: BridgeFilter,
    pub extra_bridge: ExtraBridge,
    pub counterbore: Counterbore,
    pub extra_solid: Option<ExtraSolid>,
    /// Promień domykania szczelin przekroju (`slice_closing_radius`) [mm].
    pub closing_radius: f64,
    pub slicing_mode: SlicingMode,
    /// Ostatnie warstwy dopasowane do wysokości modelu (`precise_z_height`).
    pub precise_z: bool,
    /// Liczba warstw kompensacji stopy słonia (`elefant_foot_compensation_layers`); 0/1 = pierwsza.
    pub elephant_foot_layers: usize,
    /// Pełne powłoki na granicach regionów filamentów (Orca / PrusaSlicer `interface_shells`):
    /// góra i dół pomalowanych regionów z ich własnego obrysu, nie całego obiektu.
    pub interface_shells: bool,
    /// Wzory rzadkiego wypełnienia z OrcaSlicera (wielolinia, zygzaki, boczne, błyskawica).
    pub infill: PatternOpts,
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
    /// Ściany i drzewka błyskawicy w środku (Orca: tylko drzewa slim / strong / hybrid).
    Lightning,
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
    /// Obszar stołu, na którym nie wolno drukować (Orca `bed_exclude_area`, np. zsyp Bambu) –
    /// wierzchołki wielokąta [mm]; pusty = brak.
    pub bed_exclude: Vec<(f64, f64)>,
    /// Obszar wykrywania oblepienia dyszy (Orca `wrapping_exclude_area` przy
    /// `enable_wrapping_detection`); pusty = brak.
    pub wrapping_exclude: Vec<(f64, f64)>,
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
    /// Cieńsze warstwy przy dolnym i górnym łuku otworów poziomych.
    pub horizontal_hole_layers: bool,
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
    /// Szczegóły ścian, wypełnienia i cięcia (kolejność, kierunki, gęstości powierzchni…).
    pub details: Details,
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
    /// Odwracanie tylko ścian wewnętrznych (`overhang_reverse_internal_only`).
    pub overhang_reverse_internal_only: bool,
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
    /// Przerwa w szwie pętli ścian (`seam_gap`) [mm]: koniec pętli skrócony o tyle.
    pub seam_gap: f64,
    /// Ściany zgodnie z ruchem wskazówek zegara (`wall_direction = cw`) – kontury są wtedy CW.
    pub wall_cw: bool,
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
    /// Szew szalowy tylko na gładkich pętlach (`seam_slope_conditional`): (najmniejszy kąt
    /// wierzchołka [rad], największy nawis w szwie [ułamek szerokości linii], 0 = bez progu).
    pub conditional: Option<(f64, f64)>,
    /// Prędkość rampy (`scarf_joint_speed`): (wartość, czy % prędkości ściany).
    pub speed: (f64, bool),
    /// Mnożnik przepływu rampy (`scarf_joint_flow_ratio`).
    pub flow_ratio: f64,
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

/// Szum fuzzy skin (Orca `fuzzy_skin_noise_type`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FuzzyNoise {
    /// Losowe przesunięcia (jednostajne).
    #[default]
    Classic,
    /// Szum Perlina (spójna tekstura).
    Perlin,
    /// Jak Perlin, ale w skupiskach.
    Billow,
    /// Wielofraktalny z grzbietami (ostre, „marmurowe” wzory).
    Ridged,
    /// Komórki Voronoi przesunięte o losową wartość (łaty).
    Voronoi,
}

/// Jak fuzzy skin zmienia ścianę (Orca `fuzzy_skin_mode`; inne niż przesunięcie tylko z Arachne).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FuzzyMode {
    /// Przesunięcie dyszy w bok.
    #[default]
    Displacement,
    /// Zmiana szerokości linii (ilości plastiku) bez ruchu w bok.
    Extrusion,
    /// Przesunięcie i szerokość razem (bez porów między obwodami).
    Combined,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FuzzyParams {
    pub kind: FuzzyKind,
    /// Największe przesunięcie punktu w bok [mm].
    pub thickness: f64,
    /// Średni odstęp punktów [mm].
    pub point_distance: f64,
    /// Także na pierwszej warstwie (`fuzzy_skin_first_layer`).
    pub first_layer: bool,
    /// Rodzaj szumu i jego parametry (`fuzzy_skin_scale` [mm], `fuzzy_skin_octaves`,
    /// `fuzzy_skin_persistence`).
    pub noise: FuzzyNoise,
    pub scale: f64,
    pub octaves: usize,
    pub persistence: f64,
    pub mode: FuzzyMode,
}

impl FuzzyParams {
    /// Klasyczny fuzzy skin (losowe przesunięcia w bok).
    pub fn classic(kind: FuzzyKind, thickness: f64, point_distance: f64, first_layer: bool) -> Self {
        FuzzyParams {
            kind,
            thickness,
            point_distance,
            first_layer,
            noise: FuzzyNoise::Classic,
            scale: 1.0,
            octaves: 4,
            persistence: 0.5,
            mode: FuzzyMode::Displacement,
        }
    }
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
        // Orca `detect_overhang_wall`: bez wykrywania nawisów ścian nie ma ich prędkości ani
        // dodatkowych obwodów nad nimi (`PerimeterGenerator`).
        let detect = flag_or(cfg, "detect_overhang_wall", true);
        let nozzle = nozzle_of(cfg);
        WallFeatures {
            scarf: scarf_kind.map(|kind| ScarfParams {
                kind,
                start_height: num(cfg, "seam_slope_start_height").max(0.0),
                entire_loop: flag(cfg, "seam_slope_entire_loop"),
                length: num(cfg, "seam_slope_min_length").max(0.0),
                steps: (num(cfg, "seam_slope_steps").round() as i64).max(1) as usize,
                inner_walls: flag(cfg, "seam_slope_inner_walls"),
                conditional: flag(cfg, "seam_slope_conditional").then(|| {
                    (
                        cfg.f64("scarf_angle_threshold").unwrap_or(155.0).clamp(0.0, 180.0).to_radians(),
                        cfg.f64("scarf_overhang_threshold").unwrap_or(40.0).max(0.0) / 100.0,
                    )
                }),
                speed: length_or_pct(cfg, "scarf_joint_speed").unwrap_or((100.0, true)),
                flow_ratio: cfg.f64("scarf_joint_flow_ratio").unwrap_or(1.0).clamp(0.0, 2.0),
            }),
            overhang_speed: (detect && flag(cfg, "enable_overhang_speed")).then(|| {
                ["overhang_1_4_speed", "overhang_2_4_speed", "overhang_3_4_speed", "overhang_4_4_speed", "bridge_speed"]
                    .map(|k| num(cfg, k))
            }),
            extra_perimeters_on_overhangs: detect && flag(cfg, "extra_perimeters_on_overhangs"),
            overhang_reverse: flag(cfg, "overhang_reverse")
                .then(|| (num(cfg, "overhang_reverse_threshold") / 100.0).max(0.0)),
            overhang_reverse_internal_only: flag(cfg, "overhang_reverse_internal_only"),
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
                first_layer: flag(cfg, "fuzzy_skin_first_layer"),
                noise: match text(cfg, "fuzzy_skin_noise_type").as_str() {
                    "perlin" => FuzzyNoise::Perlin,
                    "billow" => FuzzyNoise::Billow,
                    "ridgedmulti" => FuzzyNoise::Ridged,
                    "voronoi" => FuzzyNoise::Voronoi,
                    _ => FuzzyNoise::Classic,
                },
                scale: cfg.f64("fuzzy_skin_scale").unwrap_or(1.0).max(0.1),
                octaves: (cfg.f64("fuzzy_skin_octaves").unwrap_or(4.0).round() as i64).clamp(1, 10) as usize,
                persistence: cfg.f64("fuzzy_skin_persistence").unwrap_or(0.5).clamp(0.01, 1.0),
                // Orca: tryby szerokości działają tylko z generatorem Arachne.
                mode: match text(cfg, "fuzzy_skin_mode").as_str() {
                    "extrusion" if text(cfg, "wall_generator") == "arachne" => FuzzyMode::Extrusion,
                    "combined" if text(cfg, "wall_generator") == "arachne" => FuzzyMode::Combined,
                    _ => FuzzyMode::Displacement,
                },
            }),
            arachne: (text(cfg, "wall_generator") == "arachne").then(|| arachne_params(cfg)),
            // Orca `seam_gap`: mm albo % średnicy dyszy (domyślnie 10%).
            seam_gap: match length_or_pct(cfg, "seam_gap") {
                Some((v, true)) => v / 100.0 * nozzle,
                Some((v, false)) => v,
                None => 0.0,
            }
            .max(0.0),
            wall_cw: text(cfg, "wall_direction") == "cw",
        }
    }
}

/// Średnica dyszy pierwszego filamentu [mm] (0,4, gdy nie ustawiona).
fn nozzle_of(cfg: &ResolvedConfig) -> f64 {
    Some(num(cfg, "nozzle_diameter")).filter(|d| *d > 0.0).unwrap_or(0.4)
}

/// Wartość „mm albo %” z tekstu (`None` – brak albo nie liczba): (wartość, czy procent).
fn length_or_pct(cfg: &ResolvedConfig, key: &str) -> Option<(f64, bool)> {
    let t = text(cfg, key);
    if t.trim().is_empty() {
        // Starsze presety mogą mieć liczbę zamiast tekstu.
        return cfg.f64(key).map(|v| (v, false));
    }
    crate::anchor::parse_length(&t)
}

fn flag_or(cfg: &ResolvedConfig, key: &str, default: bool) -> bool {
    cfg.get_for(key, 0).and_then(|r| r.value.as_bool()).unwrap_or(default)
}

impl Details {
    pub fn from_config(cfg: &ResolvedConfig) -> (Details, Vec<String>) {
        let mut unsupported = Vec::new();
        let mut template = |key: &str| {
            let t = text(cfg, key);
            if t.trim().is_empty() {
                return None;
            }
            let parsed = RotateTemplate::parse(&t);
            if parsed.is_none() {
                unsupported.push(i18n::tr!(
                    "`{key}` = `{value}` – only lists of angles (absolute or +/− relative) are supported",
                    key = key,
                    value = t
                ));
            }
            parsed
        };
        let solid_template = template("solid_infill_rotate_template");
        let sparse_template = template("sparse_infill_rotate_template");
        let nozzle = nozzle_of(cfg);
        let pct = |key: &str| cfg.f64(key).map(|v| (v / 100.0).clamp(0.0, 1.0));
        let extra_text = text(cfg, "extra_solid_infills");
        let extra_solid = ExtraSolid::parse(&extra_text);
        if extra_solid.is_none() && !extra_text.trim().is_empty() {
            unsupported.push(i18n::tr!(
                "`{key}` = `{value}` – use N, N#K or a list of layer numbers",
                key = "extra_solid_infills",
                value = extra_text
            ));
        }
        if flag(cfg, "precise_outer_wall") && text(cfg, "wall_generator") != "classic" {
            unsupported.push(i18n::tr!("precise outer wall is only used with the classic wall generator"));
        }
        let details = Details {
            one_wall_first_layer: flag(cfg, "only_one_wall_first_layer") && num(cfg, "bottom_shell_layers") >= 1.0,
            alternate_extra_wall: flag(cfg, "alternate_extra_wall"),
            precise_outer_wall: flag(cfg, "precise_outer_wall"),
            infill_first: flag(cfg, "is_infill_first"),
            stagger_inner_seams: flag(cfg, "staggered_inner_seams"),
            wipe_before_outer: flag(cfg, "wipe_before_external_loop").then_some(nozzle),
            wipe_on_loops: flag(cfg, "wipe_on_loops").then_some(nozzle),
            gap_fill_min_length: num(cfg, "filter_out_gap_fill").max(0.0),
            // Brak klucza w presetach (dawne presety Plyline, PrusaSlicer, Cura) – jak dawniej:
            // kierunek rzadkiego wypełnienia. Import z Orki zapisuje go zawsze.
            solid_angle: cfg.f64("solid_infill_direction").filter(|_| !unset(cfg, "solid_infill_direction")),
            solid_template,
            sparse_template,
            internal_solid_pattern: match text(cfg, "internal_solid_infill_pattern").as_str() {
                "monotonic_lines" => Some(SolidPattern::MonotonicLines),
                "rectilinear" => Some(SolidPattern::Rectilinear),
                "concentric" => Some(SolidPattern::Concentric),
                _ => None,
            },
            top_bottom_overlap: pct("top_bottom_infill_wall_overlap"),
            top_density: pct("top_surface_density").filter(|d| *d < 1.0),
            bottom_density: pct("bottom_surface_density").filter(|d| *d < 1.0).map(|d| d.max(0.1)),
            no_narrow_solid: !flag_or(cfg, "detect_narrow_internal_solid_infill", true),
            bridge_filter: match text(cfg, "dont_filter_internal_bridges").as_str() {
                "limited" => BridgeFilter::Limited,
                "nofilter" => BridgeFilter::None,
                _ => BridgeFilter::Filter,
            },
            extra_bridge: {
                let m = text(cfg, "enable_extra_bridge_layer");
                ExtraBridge {
                    external: m == "external_bridge_only" || m == "apply_to_all",
                    internal: m == "internal_bridge_only" || m == "apply_to_all",
                }
            },
            counterbore: match text(cfg, "counterbore_hole_bridging").as_str() {
                "partiallybridge" => Counterbore::Partial,
                "sacrificiallayer" => Counterbore::Sacrificial,
                _ => Counterbore::None,
            },
            extra_solid,
            closing_radius: num(cfg, "slice_closing_radius").max(0.0),
            slicing_mode: match text(cfg, "slicing_mode").as_str() {
                "even_odd" => SlicingMode::EvenOdd,
                "close_holes" => SlicingMode::CloseHoles,
                _ => SlicingMode::Regular,
            },
            precise_z: flag(cfg, "precise_z_height"),
            elephant_foot_layers: (num(cfg, "elefant_foot_compensation_layers").round() as i64).max(0) as usize,
            interface_shells: flag(cfg, "interface_shells"),
            infill: pattern_opts(cfg, nozzle),
        };
        (details, unsupported)
    }
}

/// Ustawienia wzorów rzadkiego wypełnienia z Orki (brak klucza = domyślna Orki).
fn pattern_opts(cfg: &ResolvedConfig, nozzle: f64) -> PatternOpts {
    let d = PatternOpts::default();
    let or = |key: &str, v: f64| cfg.f64(key).filter(|x| x.is_finite()).unwrap_or(v);
    let frac = |key: &str, v: f64| (or(key, v * 100.0) / 100.0).clamp(0.0, 1.0);
    // Szerokość 0 = automatyczna (średnica dyszy, jak domyślne 100% w Orce).
    let width = |key: &str| Some(or(key, nozzle)).filter(|w| *w > 0.0).unwrap_or(nozzle);
    PatternOpts {
        multiline: (or("fill_multiline", 1.0).round() as i64).clamp(1, 10) as usize,
        shift_step: or("infill_shift_step", d.shift_step).max(0.0),
        symmetric_y: flag(cfg, "symmetric_infill_y_axis"),
        locked: LockedZag {
            skin_width: width("skin_infill_line_width"),
            skeleton_width: width("skeleton_infill_line_width"),
            skin_density: frac("skin_infill_density", d.locked.skin_density),
            skeleton_density: frac("skeleton_infill_density", d.locked.skeleton_density),
            skin_depth: or("skin_infill_depth", d.locked.skin_depth).max(0.0),
            lock_depth: or("infill_lock_depth", d.locked.lock_depth).max(0.0),
        },
        lateral_angles: (
            or("lateral_lattice_angle_1", d.lateral_angles.0).clamp(-75.0, 75.0),
            or("lateral_lattice_angle_2", d.lateral_angles.1).clamp(-75.0, 75.0),
        ),
        overhang_angle: or("infill_overhang_angle", d.overhang_angle).clamp(15.0, 75.0),
        lightning_angles: (
            or("lightning_overhang_angle", 45.0).clamp(5.0, 85.0),
            or("lightning_prune_angle", 45.0).clamp(5.0, 85.0),
            or("lightning_straightening_angle", 45.0).clamp(5.0, 85.0),
        ),
    }
}

/// Obrót obiektu wokół osi Z [°] z macierzy umieszczenia (4 × 4, kolumnami), zaokrąglony do
/// 0,01°: kąt odchylenia (yaw) z rozkładu Eulera Z-Y-X jak Orca (`atan2(m10, m00)`), po usunięciu
/// skali; odbicie lustrzane (ujemny wyznacznik) traktowane jak odbicie osi X obiektu, a przy osi X
/// obiektu skierowanej pionowo (blokada przegubu) kąt z osi Y.
pub fn model_z_rotation(m: &[f64; 16]) -> f64 {
    let col = |c: usize| [m[4 * c], m[4 * c + 1], m[4 * c + 2]];
    let norm = |v: [f64; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if l > 0.0 { [v[0] / l, v[1] / l, v[2] / l] } else { v }
    };
    let (mut x, y, z) = (norm(col(0)), norm(col(1)), norm(col(2)));
    let det =
        x[0] * (y[1] * z[2] - y[2] * z[1]) - x[1] * (y[0] * z[2] - y[2] * z[0]) + x[2] * (y[0] * z[1] - y[1] * z[0]);
    if det < 0.0 {
        x = [-x[0], -x[1], -x[2]];
    }
    let yaw = if x[2].abs() < 1.0 - 1e-9 { x[1].atan2(x[0]) } else { (-y[0]).atan2(y[1]) };
    let deg = (yaw.to_degrees() * 100.0).round() / 100.0;
    if deg.abs() < 1e-9 { 0.0 } else { deg }
}

/// Kierunki obrócone razem z modelem (Orca `align_infill_direction_to_model`): zmiany ustawień
/// obiektu obróconego na stole o `rotation_deg` (obrót wokół osi Z, `atan2(m10, m00)`).
/// Orca dodaje obrót do kąta wypełnienia rzadkiego i pełnego, mostów o stałym kierunku i
/// prasowania o stałym kącie; tu – do odpowiednich ustawień (kąty bezwzględne szablonów obrotu
/// też, względne bez zmian). Pusto, gdy opcja wyłączona albo obiekt nieobrócony.
pub fn model_aligned_directions(cfg: &ResolvedConfig, rotation_deg: f64) -> Vec<(String, serde_json::Value)> {
    let rot = rotation_deg.rem_euclid(360.0);
    if !flag(cfg, "align_infill_direction_to_model") || rot.min(360.0 - rot) < 1e-6 {
        return Vec::new();
    }
    // Zakres ustawień 0..360°; dla mostów 0 = automatyczny, więc kierunek 0° zapisany jako 360°.
    let turn = |a: f64| {
        let r = (((a + rot).rem_euclid(360.0)) * 1e6).round() / 1e6;
        if r <= 0.0 || r >= 360.0 { 360.0 } else { r }
    };
    let mut out = Vec::new();
    // Kierunek rzadkiego wypełnienia zawsze (domyślny też jest kątem); pełnego – tylko ustawiony,
    // bo nieustawiony idzie za `infill_direction` (jak w [`Details`]).
    if let Some(a) = cfg.f64("infill_direction") {
        out.push(("infill_direction".to_string(), serde_json::json!(turn(a))));
    }
    if !unset(cfg, "solid_infill_direction")
        && let Some(a) = cfg.f64("solid_infill_direction")
    {
        out.push(("solid_infill_direction".to_string(), serde_json::json!(turn(a))));
    }
    for key in ["bridge_angle", "internal_bridge_angle"] {
        if let Some(a) = cfg.f64(key).filter(|a| *a > 0.0) {
            out.push((key.to_string(), serde_json::json!(turn(a))));
        }
    }
    // Prasowanie względne obraca się z kierunkiem pełnego wypełnienia; stałe – samo.
    if flag(cfg, "ironing_angle_fixed") {
        // Nieustawiony kąt prasowania = 45° (jak w `IroningParams`).
        let base = if unset(cfg, "ironing_angle") { 45.0 } else { num(cfg, "ironing_angle") };
        let a = base + rot;
        let a = if a > 360.0 { a - 360.0 } else { a };
        out.push(("ironing_angle".to_string(), serde_json::json!((a * 1e6).round() / 1e6)));
    }
    for key in ["sparse_infill_rotate_template", "solid_infill_rotate_template"] {
        let t = text(cfg, key);
        if RotateTemplate::parse(&t).is_none() {
            continue;
        }
        let shifted: Vec<String> = t
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|x| !x.is_empty())
            .map(|tok| {
                if tok.starts_with('+') || tok.starts_with('-') {
                    return tok.to_string();
                }
                let deg = match tok.strip_suffix('%') {
                    Some(b) => b.parse::<f64>().unwrap_or(0.0) * 3.6,
                    None => tok.parse::<f64>().unwrap_or(0.0),
                };
                let r = ((deg + rot).rem_euclid(360.0) * 1e6).round() / 1e6;
                format!("{r}")
            })
            .collect();
        out.push((key.to_string(), serde_json::json!(shifted.join(","))));
    }
    out
}

/// Klucz nieustawiony w żadnym presecie ani zmianie (wartość domyślna schematu).
fn unset(cfg: &ResolvedConfig, key: &str) -> bool {
    match cfg.entries.get(key) {
        Some(config::resolve::Entry::Global(r)) => r.source.layer == config::resolve::Layer::Default,
        Some(config::resolve::Entry::PerExtruder(rs)) => {
            rs.iter().all(|r| r.source.layer == config::resolve::Layer::Default)
        }
        None => true,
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
        min_length_factor: cfg.f64("min_length_factor").unwrap_or(0.5).clamp(0.0, 25.0),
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
    /// Ściana zewnętrzna i wewnętrzne (Orca `outer_wall_filament_id`, `inner_wall_filament_id`;
    /// domyślnie filament ścian).
    pub outer_wall: usize,
    pub inner_wall: usize,
    /// Górna i dolna powierzchnia (Orca `top_surface_filament_id`, `bottom_surface_filament_id`;
    /// domyślnie filament pełnego wypełnienia). Dolna = pełne wypełnienie pierwszej warstwy.
    pub top: usize,
    pub bottom: usize,
    /// Podpory i ich warstwa styku (None = bieżący filament, bez zmiany).
    pub support: Option<usize>,
    pub support_interface: Option<usize>,
}

impl Tools {
    /// Filament typu linii (None = dowolny, bez zmiany narzędzia).
    pub fn for_role(&self, role: crate::toolpath::Role) -> Option<usize> {
        self.for_role_at(role, false)
    }

    /// Filament typu linii w warstwie; `first_layer` – pełne wypełnienie pierwszej warstwy to
    /// dolna powierzchnia (Orca `erBottomSurface`).
    pub fn for_role_at(&self, role: crate::toolpath::Role, first_layer: bool) -> Option<usize> {
        use crate::toolpath::Role::*;
        match role {
            OuterWall => Some(self.outer_wall),
            InnerWall | GapFill => Some(self.inner_wall),
            SparseInfill => Some(self.sparse),
            SolidInfill if first_layer => Some(self.bottom),
            TopSolidInfill | Ironing => Some(self.top),
            SolidInfill | BridgeInfill | InternalBridgeInfill => Some(self.solid),
            Support => self.support,
            SupportInterface => self.support_interface,
            Skirt | Brim | WipeTower => None,
        }
    }

    /// Indeksy ograniczone do liczby filamentów płyty; zwraca `true`, gdy trzeba było poprawić.
    pub fn clamp(&mut self, extruders: usize) -> bool {
        let last = extruders.max(1) - 1;
        let mut fixed = false;
        for t in [
            &mut self.object,
            &mut self.wall,
            &mut self.sparse,
            &mut self.solid,
            &mut self.outer_wall,
            &mut self.inner_wall,
            &mut self.top,
            &mut self.bottom,
        ] {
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
    /// Dodatkowy przepływ i odstęp linii płukania (Orca `wipe_tower_extra_flow`,
    /// `wipe_tower_extra_spacing`, ułamek: 1 = 100 %).
    pub extra_flow: f64,
    pub extra_spacing: f64,
    /// Kształt ściany wieży (Orca `wipe_tower_wall_type`).
    pub wall: TowerWall,
    /// Kąt wierzchołka stożka stabilizującego [°] (Orca `wipe_tower_cone_angle`, ściana `cone`).
    pub cone_angle: f64,
    /// Szerokość żeber [mm] i ich dodatkowa długość [mm] (Orca `wipe_tower_rib_width`,
    /// `wipe_tower_extra_rib_length`), zaokrąglenie narożników ściany (`wipe_tower_fillet_wall`).
    pub rib_width: f64,
    pub extra_rib: f64,
    pub fillet: bool,
    /// Obrót wieży wokół lewego dolnego rogu [°] (Orca `wipe_tower_rotation_angle`).
    pub rotation: f64,
    /// Największy odstęp linii rzadkiej części wieży [mm] (Orca `wipe_tower_bridging`).
    pub bridging: f64,
    /// Przerwa w ścianie wieży przy wejściu każdej zmiany (Orca `prime_tower_skip_points`).
    pub skip_points: bool,
    /// Bez rzadkich warstw: wieża tylko na warstwach ze zmianą, ułożona ciasno w dół
    /// (Orca / PrusaSlicer `wipe_tower_no_sparse_layers`).
    pub no_sparse: bool,
    /// Filament obwodu i rzadkiej części wieży (Orca `wipe_tower_filament`, od 0; None =
    /// dowolny – nierozpuszczalny i nie podporowy, gdy jest).
    pub filament: Option<usize>,
    /// Orca `enable_tower_interface_features`: na warstwach ze zmianami wieża drukuje styk
    /// materiałów (temperatura, dodatkowe płukanie, wolniejsza wieża warstwę wyżej).
    pub interface: bool,
    /// Orca `single_extruder_multi_material_priming`: napełnienie wszystkich filamentów na
    /// przedniej krawędzi stołu przed wydrukiem (tylko wieża typu 2).
    pub priming: bool,
}

/// Kształt ściany wieży czyszczącej (Orca `WipeTowerWallType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TowerWall {
    #[default]
    Rectangle,
    /// Stożek stabilizujący u podstawy (tylko wieża typu 2).
    Cone,
    /// Cztery żebra po przekątnych, wieża kwadratowa.
    Rib,
}

/// Wieża typu 1 (Bambu, drukarki z obcinaczem: wieża tylko napełnia dyszę, płucze drukarka)
/// czy typu 2 (PrusaSlicer: płukanie na wieży) – Orca `wipe_tower_type`, dla drukarek Bambu
/// zawsze typ 1 (`Print::wipe_tower_type`).
pub fn tower_type1(cfg: &ResolvedConfig) -> bool {
    text(cfg, "gcode_flavor") == "bambu" || text(cfg, "wipe_tower_type") == "type1"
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
    /// Jedna dysza, płukanie poza wieżą (Orca `purge_in_prime_tower` = 0, np. zsyp przy
    /// obcinaczu filamentu): slicer nie płucze – cała objętość z macierzy trafia do G-code zmiany
    /// jako `flush_length` (płukać musi drukarka / firmware albo G-code producenta), na wieży
    /// tylko `prime_volume`, bez płukania w obiekty.
    Printer,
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
    /// Długość, którą ekstruder chwyta przy ładowaniu (Orca `grab_length`, Bambu H2/X2) – o tyle
    /// razy 2,4 mm³ mniej płucze drukarka [mm]. Orca (`GCode::set_extruder`:
    /// `grab_length.get_at(new_extruder_id) * 2.4`, odejmowane od objętości z macierzy) bierze
    /// wartość dyszy, do której trafia nowy filament – przy jednej dyszy pierwszą wartość.
    pub grab: Vec<f64>,
    /// Napełnienie na wieży typu 1 każdego filamentu po zmianie na niego [mm³] (Orca
    /// `filament_prime_volume`, zamiast `prime_volume`); puste = `prime_volume`.
    pub prime: Vec<f64>,
    /// Filamenty podporowe (Orca `filament_is_support`): jak rozpuszczalne – nic nie jest
    /// w nie płukane i one nie są płukane w obiekty (`WipingExtrusions::mark_wiping_extrusions`).
    pub support: Vec<bool>,
    /// Dodatkowe płukanie na wieży po zmianie na każdy filament [mm³] (Orca
    /// `enable_tower_interface_features`: `filament_tower_interface_purge_volume` [mm] × pole
    /// przekroju filamentu, `WipeTower2::tool_change`); puste = bez.
    pub tower_extra: Vec<f64>,
}

impl PurgeParams {
    pub fn from_config(cfg: &ResolvedConfig) -> PurgeParams {
        let n = cfg.extruders.max(1);
        // Brak klucza (starsze presety) = płukanie na wieży, jak domyślnie w Orce.
        let in_tower = cfg.get_for("purge_in_prime_tower", 0).and_then(|r| r.value.as_bool()).unwrap_or(true);
        // Wieża typu 1 (Bambu, drukarki z obcinaczem): płucze drukarka (`flush_length`), wieża
        // tylko napełnia dyszę; `purge_in_prime_tower` nie ma znaczenia (Orca `Print::
        // _make_wipe_tower` – gałąź `!is_wipe_tower_type2`, Print.cpp:5646; dotyczy też drukarek
        // innych niż Bambu, gdy `wipe_tower_type` = type1 – `Print::wipe_tower_type` wymusza typ 1
        // tylko dla BBL, a dla pozostałych bierze ustawienie).
        let type1 = tower_type1(cfg);
        let mode = if text(cfg, "gcode_flavor") == "bambu" || (type1 && flag(cfg, "single_extruder_multi_material")) {
            PurgeMode::Bambu
        } else if flag(cfg, "single_extruder_multi_material") && !in_tower {
            PurgeMode::Printer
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
            // Jedna dysza dla wszystkich filamentów – wartość pierwszego ekstrudera (dyszy).
            grab: vec![f("grab_length", 0).max(0.0); n],
            // Bez ustawionego `filament_prime_volume` (domyślna wartość schematu, np. starsze presety
            // Bambu) – `prime_volume`, jak dotąd.
            prime: if type1 {
                (0..n)
                    .map(|e| match cfg.get_for("filament_prime_volume", e) {
                        Some(r) if r.source.layer != config::resolve::Layer::Default => {
                            r.value.as_f64().unwrap_or(0.0).max(0.0)
                        }
                        _ => num(cfg, "prime_volume").max(0.0),
                    })
                    .collect()
            } else {
                Vec::new()
            },
            support: (0..n)
                .map(|e| cfg.get_for("filament_is_support", e).and_then(|r| r.value.as_bool()).unwrap_or(false))
                .collect(),
            tower_extra: if !type1 && flag(cfg, "enable_prime_tower") && flag(cfg, "enable_tower_interface_features") {
                (0..n)
                    .map(|e| {
                        f("filament_tower_interface_purge_volume", e).max(0.0)
                            * PI
                            * (f("filament_diameter", e) / 2.0).powi(2)
                    })
                    .collect()
            } else {
                Vec::new()
            },
        }
    }

    /// Napełnienie dyszy na wieży po zmianie na filament `to` (bez płukania koloru) [mm³]:
    /// wieża typu 1 – `filament_prime_volume` filamentu, inaczej `prime_volume`.
    pub fn prime_for(&self, to: usize) -> f64 {
        self.prime.get(to).copied().unwrap_or(self.prime_volume)
    }

    /// Dodatkowe płukanie styku materiałów na wieży po zmianie na `to` [mm³].
    pub fn extra_for(&self, to: usize) -> f64 {
        self.tower_extra.get(to).copied().unwrap_or(0.0)
    }

    pub fn is_support(&self, e: usize) -> bool {
        self.support.get(e).copied().unwrap_or(false)
    }

    /// Płukanie w drukarce po odjęciu tego, co ekstruder wytłacza przy chwytaniu nowego
    /// filamentu (Orca: `wipe_volume - grab_length * 2.4`) [mm³].
    pub fn printer_flush(&self, to: usize, volume: f64) -> f64 {
        (volume - self.grab.get(to).copied().unwrap_or(0.0) * 2.4).max(0.0)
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

/// Punkty „XxY” rozdzielone przecinkami lub średnikami (format OrcaSlicera, np.
/// `bed_exclude_area` = „0x0,18x0,18x28,0x28”); niepoprawne pomijane.
pub fn parse_points(text: &str) -> Vec<(f64, f64)> {
    text.split([',', ';'])
        .filter_map(|w| {
            let (x, y) = w.trim().split_once(['x', 'X'])?;
            let (x, y) = (x.trim().parse::<f64>().ok()?, y.trim().parse::<f64>().ok()?);
            (x.is_finite() && y.is_finite()).then_some((x, y))
        })
        .collect()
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
    /// Czas jednego odcinka prędkości [s]: 0,25 s w profilu PrusaSlicera; przy rammingu
    /// wielu narzędzi (Orca `filament_multitool_ramming`) jeden odcinek objętość / przepływ.
    pub step_s: f64,
    /// Ramming przed zmianą ekstrudera (wieża typu 1, Orca `filament_change_length`): dysza
    /// stygnie do tej temperatury w czasie rammingu (`filament_pre_cooling_temperature`, 0 = bez).
    pub pre_cool: i64,
    /// Ruch wsteczny bez wytłaczania po rammingu [s] (`filament_ramming_travel_time`).
    pub reverse_s: f64,
    /// Po rammingu filament jest wyciągany do rurki chłodzącej (jedna dysza, MMU – PrusaSlicer
    /// `toolchange_Unload`); przy osobnych dyszach tylko zwykła retrakcja.
    pub unload: bool,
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
        Some(RammingProfile {
            width_pct: nums[0].max(1.0),
            step_pct: nums[1].max(1.0),
            speeds,
            step_s: RAMMING_STEP_S,
            pre_cool: 0,
            reverse_s: 0.0,
            unload: true,
        })
    }

    /// Ramming o stałym przepływie `flow` [mm³/s] i objętości `volume` [mm³] (jeden odcinek).
    pub fn constant(volume: f64, flow: f64, width_pct: f64) -> Option<RammingProfile> {
        (volume > 0.0 && flow > 0.0).then(|| RammingProfile {
            width_pct,
            step_pct: 100.0,
            speeds: vec![flow],
            step_s: volume / flow,
            pre_cool: 0,
            reverse_s: 0.0,
            unload: false,
        })
    }

    /// Objętość rammingu [mm³].
    pub fn volume(&self) -> f64 {
        self.speeds.iter().sum::<f64>() * self.step_s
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

/// Ramming filamentu `e` przed jego zmianą na wieży, zależnie od drukarki (None = bez):
/// - jedna dysza (MMU): profil PrusaSlicera ([`ramming_enabled`], [`ramming_profile`]);
/// - osobne narzędzia, wieża typu 2: Orca `filament_multitool_ramming` – objętość
///   `filament_multitool_ramming_volume` z przepływem `filament_multitool_ramming_flow`, linią
///   2× szerszą (`WipeTower2::set_extruder`: `ramming_line_width_multiplicator = 2`);
/// - osobne narzędzia, wieża typu 1: Orca `filament_change_length` [mm filamentu] z prędkością
///   `filament_ramming_volumetric_speed` (−1 = maks. prędkość objętościowa), studzenie do
///   `filament_pre_cooling_temperature` i ruch wsteczny `filament_ramming_travel_time`
///   (`WipeTower::set_toolchange` / `toolchange_wipe_new`, zmiana ekstrudera).
pub fn tool_ramming(cfg: &ResolvedConfig, e: usize) -> Option<RammingProfile> {
    if cfg.extruders < 2 || !flag(cfg, "enable_prime_tower") {
        return None;
    }
    if flag(cfg, "single_extruder_multi_material") {
        return if ramming_enabled(cfg) { ramming_profile(cfg, e) } else { None };
    }
    let f = |k: &str| cfg.get_for(k, e).and_then(|r| r.value.as_f64()).unwrap_or(0.0);
    let b = |k: &str| cfg.get_for(k, e).and_then(|r| r.value.as_bool()).unwrap_or(false);
    if tower_type1(cfg) {
        let d = f("filament_diameter");
        let volume = f("filament_change_length").max(0.0) * PI * (d / 2.0).powi(2);
        let v = f("filament_ramming_volumetric_speed");
        let flow = if v > 0.0 { v } else { f("filament_max_volumetric_speed") };
        let flow = if flow > 0.0 { flow } else { 10.0 };
        RammingProfile::constant(volume, flow, 100.0).map(|p| RammingProfile {
            pre_cool: f("filament_pre_cooling_temperature").round().max(0.0) as i64,
            reverse_s: f("filament_ramming_travel_time").max(0.0),
            ..p
        })
    } else if b("filament_multitool_ramming") {
        RammingProfile::constant(f("filament_multitool_ramming_volume"), f("filament_multitool_ramming_flow"), 200.0)
    } else {
        None
    }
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
    /// Stały kierunek mostów wewnętrznych (`internal_bridge_angle`) [°] (None = automatycznie).
    pub internal_angle: Option<f64>,
    /// Mosty zewnętrzne / wewnętrzne liniami okrągłymi o średnicy dyszy [mm] (None = linie
    /// zwykłej szerokości i wysokości warstwy).
    pub thick: Option<f64>,
    pub thick_internal: Option<f64>,
}

impl Default for BridgeParams {
    fn default() -> Self {
        BridgeParams {
            anchor: 2.0,
            angle: None,
            density: 1.0,
            internal_density: 1.0,
            internal_angle: None,
            thick: None,
            thick_internal: None,
        }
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
    /// Mosty krótsze niż tyle [mm] (w obu kierunkach) bez podpór (Orca `max_bridge_length`;
    /// None = podpory pod wszystkimi mostami).
    pub max_bridge_length: Option<f64>,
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

/// Procent z ustawienia jako ułamek, co najmniej 1 (brak klucza = 100 %).
fn pct_factor(cfg: &ResolvedConfig, key: &str) -> f64 {
    (cfg.f64(key).unwrap_or(100.0) / 100.0).clamp(1.0, 3.0)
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
        let wall = pick("wall_filament");
        let solid = pick("solid_infill_filament");
        Tools {
            object,
            wall,
            sparse: pick("sparse_infill_filament"),
            solid,
            outer_wall: opt("outer_wall_filament").unwrap_or(wall),
            inner_wall: opt("inner_wall_filament").unwrap_or(wall),
            top: opt("top_surface_filament").unwrap_or(solid),
            bottom: opt("bottom_surface_filament").unwrap_or(solid),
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
            "zigzag" => SparsePattern::ZigZag,
            "crosszag" => SparsePattern::CrossZag,
            "lockedzag" => SparsePattern::LockedZag,
            "lateral-lattice" => SparsePattern::LateralLattice,
            "lateral-honeycomb" => SparsePattern::LateralHoneycomb,
            "lightning" => SparsePattern::Lightning,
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
        .map(|kind| {
            // Orca (`Fill.cpp`, `make_ironing`): odstęp i odsunięcie z filamentu prasującego
            // (`filament_ironing_spacing`, `filament_ironing_inset`), gdy ustawione.
            let e = Params::tools_from(cfg).top.min(cfg.extruders.max(1) - 1);
            let own = |k: &str| cfg.get_for(k, e).and_then(|r| r.value.as_f64()).filter(|v| *v >= 0.0);
            (kind, own("filament_ironing_spacing"), own("filament_ironing_inset"))
        })
        .map(|(kind, spacing, inset)| IroningParams {
            kind,
            spacing: spacing.unwrap_or_else(|| num(cfg, "ironing_spacing")).max(0.02),
            inset: inset.unwrap_or_else(|| num(cfg, "ironing_inset")).max(0.0),
            // Brak klucza w presetach – dawny kierunek (45° do linii górnej powierzchni, jak
            // PrusaSlicer); import z Orki zapisuje go zawsze (Orca: 0).
            angle: if unset(cfg, "ironing_angle") { 45.0 } else { num(cfg, "ironing_angle") },
            fixed: flag(cfg, "ironing_angle_fixed"),
            concentric: text(cfg, "ironing_pattern") == "concentric",
        });
        // Kolejność obiektów w warstwie (Orca `print_order`, druk warstwami): tylko najbliższy
        // sąsiad; przy druku po obiekcie kolejność wyznacza lista obiektów (`sequential`).
        if text(cfg, "print_sequence") != "by_object" && !matches!(text(cfg, "print_order").as_str(), "" | "default") {
            unsupported.push(i18n::tr!("object order within a layer other than the default (print_order)"));
        }
        // Brak klucza w starszych presetach = wartości domyślne.
        let pct = |key: &str, default: f64| cfg.f64(key).map(|v| (v / 100.0).clamp(0.05, 1.0)).unwrap_or(default);
        let bridge = BridgeParams {
            anchor: cfg.f64("bridge_anchor").unwrap_or(2.0).max(0.0),
            angle: cfg.f64("bridge_angle").filter(|a| a.abs() > 1e-9),
            density: pct("bridge_density", 1.0),
            internal_density: pct("internal_bridge_density", 1.0),
            internal_angle: cfg.f64("internal_bridge_angle").filter(|a| a.abs() > 1e-9),
            // Mosty grubości średnicy dyszy (Orca `thick_bridges`, `thick_internal_bridges`).
            thick: flag(cfg, "thick_bridges").then(|| nozzle_of(cfg)),
            thick_internal: flag_or(cfg, "thick_internal_bridges", false).then(|| nozzle_of(cfg)),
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
        let (details, more) = Details::from_config(cfg);
        unsupported.extend(more);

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
            bed_exclude: Some(parse_points(&text(cfg, "bed_exclude_area")))
                .filter(|p| p.len() >= 3)
                .unwrap_or_default(),
            wrapping_exclude: Some(parse_points(&text(cfg, "wrapping_exclude_area")))
                .filter(|p| p.len() >= 3 && flag(cfg, "enable_wrapping_detection"))
                .unwrap_or_default(),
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
            horizontal_hole_layers: flag(cfg, "horizontal_hole_layers"),
            ironing,
            extruders: cfg.extruders.max(1),
            tools: Params::tools_from(cfg),
            tower: flag(cfg, "enable_prime_tower").then(|| {
                let pos = |k: &str| Some(num(cfg, k)).filter(|v| *v >= 0.0);
                let type1 = tower_type1(cfg);
                TowerParams {
                    width: num(cfg, "prime_tower_width").max(5.0),
                    brim: num(cfg, "prime_tower_brim_width").max(0.0),
                    x: pos("wipe_tower_x"),
                    y: pos("wipe_tower_y"),
                    ram: {
                        let lw = num(cfg, "infill_line_width").max(0.1);
                        ram_lane_params(lw, (0..cfg.extruders).filter_map(|e| tool_ramming(cfg, e)))
                    },
                    // Wieża typu 1 (Orca `WipeTower`): bez dodatkowego przepływu, odstęp linii
                    // z `prime_tower_infill_gap` (`m_extra_spacing`).
                    extra_flow: if type1 { 1.0 } else { pct_factor(cfg, "wipe_tower_extra_flow") },
                    extra_spacing: pct_factor(
                        cfg,
                        if type1 { "prime_tower_infill_gap" } else { "wipe_tower_extra_spacing" },
                    ),
                    wall: match text(cfg, "wipe_tower_wall_type").as_str() {
                        // Orca: stożek tylko w wieży typu 2 (`Print.cpp`: `has_cone`).
                        "cone" if !type1 => TowerWall::Cone,
                        "rib" => TowerWall::Rib,
                        _ => TowerWall::Rectangle,
                    },
                    cone_angle: num(cfg, "wipe_tower_cone_angle").clamp(0.0, 90.0),
                    rib_width: num(cfg, "wipe_tower_rib_width").max(0.0),
                    extra_rib: num(cfg, "wipe_tower_extra_rib_length"),
                    fillet: flag(cfg, "wipe_tower_fillet_wall"),
                    rotation: num(cfg, "wipe_tower_rotation_angle"),
                    bridging: cfg.f64("wipe_tower_bridging").unwrap_or(10.0).max(1.0),
                    skip_points: flag(cfg, "prime_tower_skip_points"),
                    no_sparse: flag(cfg, "wipe_tower_no_sparse_layers"),
                    filament: Some(num(cfg, "wipe_tower_filament").round() as i64)
                        .filter(|&f| f >= 1)
                        .map(|f| (f as usize - 1).min(cfg.extruders.max(1) - 1)),
                    interface: flag(cfg, "enable_tower_interface_features"),
                    priming: !type1 && flag(cfg, "single_extruder_multi_material_priming"),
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
                top_layers: num(cfg, "top_color_penetration_layers").max(0.0) as usize,
                bottom_layers: num(cfg, "bottom_color_penetration_layers").max(0.0) as usize,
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
            details,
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
    // Drukarka na granulat (Orca `pellet_modded_printer`): średnica z `pellet_flow_coefficient`.
    let pellet = on("pellet_modded_printer", false) && f("pellet_flow_coefficient", 0.0) > 0.0;
    let filament = if pellet {
        (4.0 * f("pellet_flow_coefficient", 0.0) / std::f64::consts::PI).sqrt()
    } else {
        f("filament_diameter", 1.75)
    }
    .max(0.1);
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
        // Orca: błyskawica tylko w drzewach slim / strong / hybrid, w pozostałych linie.
        "lightning" if is_tree && tree_style != TreeStyle::Organic => SupportBasePattern::Lightning,
        // Domyślny: drzewa puste w środku (poza hybrydowymi), zwykłe – linie (Orca).
        "default" | "" if is_tree && tree_style != TreeStyle::Hybrid => SupportBasePattern::Hollow,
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
        max_bridge_length: cfg.f64("max_bridge_length").filter(|v| *v > 0.0),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toolpath::Role;

    #[test]
    fn points_in_orca_format() {
        assert_eq!(parse_points("0x0,18x0, 18x28 ;0X28"), vec![(0.0, 0.0), (18.0, 0.0), (18.0, 28.0), (0.0, 28.0)]);
        assert_eq!(parse_points("1.5x-2,bad,3x"), vec![(1.5, -2.0)]);
        assert!(parse_points("").is_empty());
    }

    #[test]
    fn feature_filaments_by_role() {
        let t = Tools {
            object: 0,
            wall: 1,
            sparse: 0,
            solid: 2,
            outer_wall: 3,
            inner_wall: 1,
            top: 4,
            bottom: 5,
            ..Default::default()
        };
        assert_eq!(t.for_role(Role::OuterWall), Some(3));
        assert_eq!(t.for_role(Role::GapFill), Some(1));
        assert_eq!(t.for_role(Role::TopSolidInfill), Some(4));
        assert_eq!(t.for_role(Role::Ironing), Some(4));
        assert_eq!(t.for_role_at(Role::SolidInfill, true), Some(5));
        assert_eq!(t.for_role_at(Role::SolidInfill, false), Some(2));
        assert_eq!(t.for_role(Role::BridgeInfill), Some(2));
    }
}

#[cfg(test)]
mod detail_tests {
    use super::*;

    #[test]
    fn rotate_template_absolute_and_relative() {
        let t = RotateTemplate::parse("0,90").unwrap();
        assert_eq!((t.angle(0), t.angle(1), t.angle(2)), (0.0, 90.0, 0.0));
        // Względne kąty narastają: +30 co warstwę od 0.
        let t = RotateTemplate::parse("0 +30 +30").unwrap();
        assert_eq!((t.angle(0), t.angle(1), t.angle(2), t.angle(3)), (0.0, 30.0, 60.0, 0.0));
        assert_eq!(RotateTemplate::parse("25%").unwrap().angle(5), 90.0);
        assert!(RotateTemplate::parse("0,90#2").is_none());
        assert!(RotateTemplate::parse(" ").is_none());
    }

    #[test]
    fn z_rotation_from_placement() {
        // Macierz kolumnami: obrót o `a` wokół Z, skala `k`, przesunięcie.
        let rz = |a: f64, k: f64| {
            let (s, c) = a.to_radians().sin_cos();
            [k * c, k * s, 0.0, 0.0, -k * s, k * c, 0.0, 0.0, 0.0, 0.0, k, 0.0, 10.0, 20.0, 0.0, 1.0]
        };
        assert_eq!(model_z_rotation(&rz(30.0, 1.0)), 30.0);
        assert_eq!(model_z_rotation(&rz(-120.0, 2.5)), -120.0);
        assert_eq!(model_z_rotation(&rz(0.004, 1.0)), 0.0);
        // Odbicie osi X przy obrocie 30°: kąt jak bez odbicia (nie 30° ± 180°).
        let mut m = rz(30.0, 1.0);
        for v in &mut m[0..3] {
            *v = -*v;
        }
        assert_eq!(model_z_rotation(&m), 30.0);
        // Pochylenie o 20° wokół X po obrocie o 45° wokół Z: kąt Z bez zmian.
        let (s, c) = 20f64.to_radians().sin_cos();
        let (sz, cz) = 45f64.to_radians().sin_cos();
        // R = Rz(45) · Rx(20), kolumny.
        let r = [cz, sz, 0.0, 0.0, -sz * c, cz * c, s, 0.0, sz * s, -cz * s, c, 0.0, 0.0, 0.0, 0.0, 1.0];
        assert_eq!(model_z_rotation(&r), 45.0);
        // Oś X obiektu pionowo (obrót o 90° wokół Y, potem 60° wokół Z): kąt z osi Y.
        let (s6, c6) = 60f64.to_radians().sin_cos();
        // R = Rz(60) · Ry(-90): X → (0,0,1), Y → (−sin60, cos60, 0).
        let r = [0.0, 0.0, 1.0, 0.0, -s6, c6, 0.0, 0.0, -c6, -s6, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0];
        assert_eq!(model_z_rotation(&r), 60.0);
    }

    #[test]
    fn directions_follow_model_rotation() {
        use config::{Entry, Layer, Resolved, Source, Value};
        // Wartości ustawione w presecie procesu; `defaults` – klucze z wartością domyślną schematu.
        let make = |align: bool, defaults: &[&str]| ResolvedConfig {
            extruders: 1,
            entries: [
                ("align_infill_direction_to_model", Value::Bool(align)),
                ("infill_direction", Value::Float(45.0)),
                ("solid_infill_direction", Value::Float(330.0)),
                ("bridge_angle", Value::Float(0.0)),
                ("internal_bridge_angle", Value::Float(10.0)),
                ("ironing_angle_fixed", Value::Bool(true)),
                ("ironing_angle", Value::Float(15.0)),
                ("sparse_infill_rotate_template", Value::Str("0,+90,25%".into())),
            ]
            .into_iter()
            .map(|(k, value)| {
                let layer = if defaults.contains(&k) { Layer::Default } else { Layer::Process };
                let source = Source { layer, preset: None };
                (k.to_string(), Entry::Global(Resolved { value, source, formula: None }))
            })
            .collect(),
            diagnostics: Vec::new(),
        };
        let cfg = |align: bool| make(align, &[]);
        // Nieustawione: pełne wypełnienie idzie za `infill_direction`, prasowanie stałe = 45°.
        let got: std::collections::HashMap<String, serde_json::Value> =
            model_aligned_directions(&make(true, &["solid_infill_direction", "ironing_angle"]), 30.0)
                .into_iter()
                .collect();
        assert!(!got.contains_key("solid_infill_direction"));
        assert_eq!(got["ironing_angle"], serde_json::json!(75.0));
        assert!(model_aligned_directions(&cfg(false), 30.0).is_empty());
        assert!(model_aligned_directions(&cfg(true), 0.0).is_empty());
        let got: std::collections::HashMap<String, serde_json::Value> =
            model_aligned_directions(&cfg(true), 30.0).into_iter().collect();
        assert_eq!(got["infill_direction"], serde_json::json!(75.0));
        assert_eq!(got["solid_infill_direction"], serde_json::json!(360.0));
        // Automatyczny kierunek mostu (0) zostaje automatyczny.
        assert!(!got.contains_key("bridge_angle"));
        assert_eq!(got["internal_bridge_angle"], serde_json::json!(40.0));
        assert_eq!(got["ironing_angle"], serde_json::json!(45.0));
        assert_eq!(got["sparse_infill_rotate_template"], serde_json::json!("30,+90,120"));
        // Obrót ujemny (−90°) = 270°.
        let got: std::collections::HashMap<String, serde_json::Value> =
            model_aligned_directions(&cfg(true), -90.0).into_iter().collect();
        assert_eq!(got["infill_direction"], serde_json::json!(315.0));
    }

    #[test]
    fn extra_solid_layers() {
        let every = ExtraSolid::parse("5").unwrap();
        let solid: Vec<usize> = (0..12).filter(|&li| every.is_solid(li)).collect();
        assert_eq!(solid, vec![4, 9]);
        let blocks = ExtraSolid::parse("5#2").unwrap();
        let solid: Vec<usize> = (0..12).filter(|&li| blocks.is_solid(li)).collect();
        assert_eq!(solid, vec![3, 4, 8, 9]);
        let list = ExtraSolid::parse("1, 3").unwrap();
        assert!(list.is_solid(0) && !list.is_solid(1) && list.is_solid(2));
        assert!(ExtraSolid::parse("x").is_none() && ExtraSolid::parse("0").is_none());
    }
}
