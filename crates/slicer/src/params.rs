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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seam {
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
    /// Uproszczony lightning: wypełnienie tylko pod górnymi powierzchniami, zbiegające do ścian pod 45°.
    Lightning,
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
}

#[derive(Debug, Clone)]
pub struct Params {
    pub layer_height: f64,
    pub first_layer_height: f64,
    pub first_layer_width: f64,
    pub outer_wall_width: f64,
    pub inner_wall_width: f64,
    pub infill_width: f64,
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
    pub seam: Seam,
    pub resolution: f64,
    pub elephant_foot: f64,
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
    pub bed_x: f64,
    pub bed_y: f64,
    pub bed_center_origin: bool,
    pub bed_circle: bool,
    pub max_height: f64,
    pub support: Option<SupportParams>,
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
    /// Szew szalowy, nawisy, jedna ściana na górze, fuzzy skin.
    pub walls_ext: WallFeatures,
    /// Ustawienia, których silnik jeszcze nie obsługuje (do ostrzeżeń).
    pub unsupported: Vec<String>,
}

/// Dodatkowe funkcje ścian (nazwy ustawień jak w OrcaSlicerze).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WallFeatures {
    /// Szew szalowy (`seam_slope_type`); None = wyłączony.
    pub scarf: Option<ScarfParams>,
    /// Podział ścian według stopnia nawisu (`enable_overhang_speed`).
    pub overhang_speed: bool,
    /// Dodatkowe obwody nad nawisami (`extra_perimeters_on_overhangs`).
    pub extra_perimeters_on_overhangs: bool,
    /// Odwracanie kierunku ścian z nawisem na parzystych warstwach – próg [ułamek szerokości linii].
    pub overhang_reverse: Option<f64>,
    /// Nawisy drukowalne (`make_overhang_printable`): (kąt od pionu [°], największe zachowane pole otworu [mm²]).
    pub printable_overhangs: Option<(f64, f64)>,
    /// Jedna ściana na górnych powierzchniach (`only_one_wall_top`): najmniejsza szerokość powierzchni [mm].
    pub one_wall_top: Option<f64>,
    /// Fuzzy skin.
    pub fuzzy: Option<FuzzyParams>,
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
            overhang_speed: flag(cfg, "enable_overhang_speed"),
            extra_perimeters_on_overhangs: flag(cfg, "extra_perimeters_on_overhangs"),
            overhang_reverse: flag(cfg, "overhang_reverse")
                .then(|| (num(cfg, "overhang_reverse_threshold") / 100.0).max(0.0)),
            printable_overhangs: flag(cfg, "make_overhang_printable").then(|| {
                (
                    num(cfg, "make_overhang_printable_angle").clamp(0.0, 90.0),
                    num(cfg, "make_overhang_printable_hole_size").max(0.0),
                )
            }),
            one_wall_top: flag(cfg, "only_one_wall_top").then(|| {
                let w = num(cfg, "min_width_top_surface");
                if w > 0.0 { w } else { 3.0 * inner_w }
            }),
            fuzzy: fuzzy_kind.map(|kind| FuzzyParams {
                kind,
                thickness: num(cfg, "fuzzy_skin_thickness").max(0.0),
                point_distance: num(cfg, "fuzzy_skin_point_distance").max(0.05),
            }),
        }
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
            SolidInfill | TopSolidInfill | BridgeInfill | Ironing => Some(self.solid),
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
    /// Objętość czyszczenia przy jednej zmianie, mm³.
    pub volume: f64,
}

/// Ustawienia podpór (None = wyłączone).
#[derive(Debug, Clone)]
pub struct SupportParams {
    /// stopnie od poziomu: powierzchnie bardziej płaskie dostają podpory
    pub threshold_angle: f64,
    pub plate_only: bool,
    pub top_z: f64,
    pub bottom_z: f64,
    pub xy_distance: f64,
    /// odstęp między liniami (krawędź–krawędź)
    pub base_spacing: f64,
    pub interface_spacing: f64,
    pub interface_layers: usize,
    pub width: f64,
    pub tree: Option<TreeParams>,
}

/// Podpory drzewiaste.
#[derive(Debug, Clone)]
pub struct TreeParams {
    /// największe odchylenie gałęzi od pionu, stopnie
    pub branch_angle: f64,
    /// odstęp czubków pod nawisem, mm
    pub tip_distance: f64,
    pub tip_diameter: f64,
    pub max_diameter: f64,
    /// przyrost średnicy w dół, stopnie
    pub diameter_angle: f64,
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
    pub fn from_config(cfg: &ResolvedConfig) -> Params {
        let mut unsupported = Vec::new();
        let sparse_pattern = match text(cfg, "sparse_infill_pattern").as_str() {
            "lines" | "rectilinear" => SparsePattern::Lines,
            "concentric" => SparsePattern::Concentric,
            "grid" => SparsePattern::Grid,
            "cubic" => SparsePattern::Cubic,
            "gyroid" => SparsePattern::Gyroid,
            "honeycomb" => SparsePattern::Honeycomb,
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
            _ => Brim::None,
        };
        let support = flag(cfg, "enable_support").then(|| SupportParams {
            threshold_angle: num(cfg, "support_threshold_angle"),
            plate_only: flag(cfg, "support_on_build_plate_only"),
            top_z: num(cfg, "support_top_z_distance").max(0.0),
            bottom_z: num(cfg, "support_bottom_z_distance").max(0.0),
            xy_distance: num(cfg, "support_object_xy_distance").max(0.0),
            base_spacing: num(cfg, "support_base_pattern_spacing").max(0.0),
            interface_spacing: num(cfg, "support_interface_spacing").max(0.0),
            interface_layers: num(cfg, "support_interface_layers").max(0.0) as usize,
            width: num(cfg, "support_line_width"),
            tree: (text(cfg, "support_type") == "tree").then(|| TreeParams {
                branch_angle: num(cfg, "tree_support_branch_angle"),
                tip_distance: num(cfg, "tree_support_branch_distance").max(0.5),
                tip_diameter: num(cfg, "tree_support_tip_diameter").max(0.1),
                max_diameter: num(cfg, "tree_support_branch_diameter"),
                diameter_angle: num(cfg, "tree_support_branch_diameter_angle"),
            }),
        });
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

        Params {
            layer_height: num(cfg, "layer_height"),
            first_layer_height: num(cfg, "initial_layer_height"),
            first_layer_width: num(cfg, "initial_layer_line_width"),
            outer_wall_width: num(cfg, "outer_wall_line_width"),
            inner_wall_width: num(cfg, "inner_wall_line_width"),
            infill_width: num(cfg, "infill_line_width"),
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
            seam,
            resolution: num(cfg, "resolution"),
            elephant_foot: num(cfg, "elephant_foot_compensation"),
            shrink_xy: shrink(cfg, "filament_shrink"),
            shrink_z: shrink(cfg, "filament_shrinkage_compensation_z"),
            contour_comp: num(cfg, "xy_contour_compensation"),
            hole_comp: num(cfg, "xy_hole_compensation"),
            roof_raise: num(cfg, "horizontal_hole_compensation").max(0.0),
            skirt_loops: num(cfg, "skirt_loops").max(0.0) as usize,
            skirt_distance: num(cfg, "skirt_distance"),
            brim,
            brim_width: num(cfg, "brim_width"),
            bed_x: num(cfg, "bed_size_x"),
            bed_y: num(cfg, "bed_size_y"),
            bed_center_origin: text(cfg, "bed_origin") == "center",
            bed_circle: text(cfg, "bed_shape") == "circle",
            max_height: num(cfg, "max_print_height"),
            support,
            brick_layers: flag(cfg, "brick_layers"),
            spiral: flag(cfg, "spiral_mode"),
            gcode: GcodeParams::from_config(cfg),
            travel: crate::travel::TravelOpts {
                reduce_retraction: flag(cfg, "reduce_infill_retraction"),
                avoid_walls: flag(cfg, "reduce_crossing_wall"),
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
            tools: {
                let object = (num(cfg, "extruder").round() as i64 - 1).max(0) as usize;
                let pick = |k: &str| match num(cfg, k).round() as i64 {
                    n if n >= 1 => (n - 1) as usize,
                    _ => object,
                };
                let opt = |k: &str| match num(cfg, k).round() as i64 {
                    n if n >= 1 => Some((n - 1) as usize),
                    _ => None,
                };
                Tools {
                    object,
                    wall: pick("wall_filament"),
                    sparse: pick("sparse_infill_filament"),
                    solid: pick("solid_infill_filament"),
                    support: opt("support_filament"),
                    support_interface: opt("support_interface_filament"),
                }
            },
            tower: flag(cfg, "enable_prime_tower").then(|| {
                let pos = |k: &str| Some(num(cfg, k)).filter(|v| *v >= 0.0);
                TowerParams {
                    width: num(cfg, "prime_tower_width").max(5.0),
                    brim: num(cfg, "prime_tower_brim_width").max(0.0),
                    x: pos("wipe_tower_x"),
                    y: pos("wipe_tower_y"),
                    volume: num(cfg, "prime_volume").max(0.0),
                }
            }),
            walls_ext: WallFeatures::from_config(cfg),
            unsupported,
        }
    }
}
