// SPDX-License-Identifier: AGPL-3.0-or-later
//! Akcje na warstwie z suwaka warstw podglądu (jak w PrusaSlicer / OrcaSlicer):
//! pauza, zmiana koloru (`M600`), przejście na inny filament i własny G-code.
//!
//! Akcja na wysokości `z` dotyczy pierwszej warstwy, której górna krawędź jest na tej
//! wysokości albo wyżej (`ToolOrdering::assign_custom_gcodes` w Orca / PrusaSlicer: warstwa
//! z `z_poniżej < z ≤ z_warstwy`). Przejście na inny filament zmienia filament wszystkich
//! linii od tej warstwy w górę (PrusaSlicer `extruder_override` w trybie „MultiAsSingle”),
//! więc zmiana filamentu, płukanie i wieża czyszcząca powstają zwykłą drogą.

use mesh::custom_gcode::{Item, Kind, Mode, PlateGcodes};
use serde::{Deserialize, Serialize};

/// Tolerancja wysokości akcji względem warstwy [mm].
pub const Z_EPS: f64 = 1e-4;

/// Rodzaj akcji.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ActionKind {
    /// Pauza (`pause_gcode`); `message` – komunikat (PrusaSlicer zapisuje go w projekcie).
    Pause {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        message: String,
    },
    /// Zmiana koloru filamentu `extruder` (od 0) na `color` (`color_change_gcode`, np. `M600`).
    ColorChange {
        #[serde(default)]
        extruder: usize,
        #[serde(default)]
        color: String,
    },
    /// Przejście na filament `extruder` (od 0) od tej warstwy – zwykła zmiana narzędzia.
    ToolChange { extruder: usize },
    /// Własny G-code.
    Custom { gcode: String },
    /// Szablon własnego G-code z ustawień drukarki (`template_custom_gcode`).
    Template,
}

/// Akcja na wysokości `z` [mm, górna krawędź warstwy nad stołem].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerAction {
    pub z: f64,
    #[serde(flatten)]
    pub kind: ActionKind,
}

impl LayerAction {
    /// Akcja z pliku 3MF PrusaSlicera / Orca (`extruder` od 1).
    pub fn from_3mf(it: &Item) -> LayerAction {
        let ext = (it.extruder.max(1) - 1) as usize;
        let kind = match it.kind {
            Kind::PausePrint => ActionKind::Pause { message: one_line(&it.extra) },
            Kind::ColorChange => ActionKind::ColorChange { extruder: ext, color: valid_color(&it.color) },
            Kind::ToolChange => ActionKind::ToolChange { extruder: ext },
            Kind::Template => ActionKind::Template,
            Kind::Custom => ActionKind::Custom { gcode: it.extra.clone() },
        };
        LayerAction { z: it.print_z, kind }
    }

    /// Akcja w zapisie 3MF; `colors` – kolory filamentów (kolor zapisywany przy zmianie narzędzia
    /// i przy zmianie koloru bez prawidłowego koloru).
    pub fn to_3mf(&self, colors: &[String]) -> Item {
        let (kind, extruder, color, extra) = match &self.kind {
            ActionKind::Pause { message } => (Kind::PausePrint, 0, String::new(), message.clone()),
            ActionKind::ColorChange { extruder, color } => {
                let c =
                    if is_color(color) { color.clone() } else { colors.get(*extruder).cloned().unwrap_or_default() };
                (Kind::ColorChange, *extruder, c, String::new())
            }
            ActionKind::ToolChange { extruder } => {
                (Kind::ToolChange, *extruder, colors.get(*extruder).cloned().unwrap_or_default(), String::new())
            }
            ActionKind::Custom { gcode } => (Kind::Custom, 0, String::new(), gcode.clone()),
            ActionKind::Template => (Kind::Template, 0, String::new(), String::new()),
        };
        Item { print_z: self.z, kind, extruder: extruder as i64 + 1, color, extra }
    }
}

/// Czy tekst to kolor `#RRGGBB`.
pub fn is_color(c: &str) -> bool {
    c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|ch| ch.is_ascii_hexdigit())
}

/// Kolor `#RRGGBB` albo pusty tekst (kolor z pliku trafia do komentarza w G-code).
pub fn valid_color(c: &str) -> String {
    let c = c.trim();
    if is_color(c) { c.to_uppercase() } else { String::new() }
}

/// Komunikat w jednej linii (`M117`): bez `\r` i `\n`.
pub fn one_line(s: &str) -> String {
    s.replace(['\r', '\n'], " ").trim().to_string()
}

/// Akcje płyty z pliku 3MF.
pub fn from_3mf(g: &PlateGcodes) -> Vec<LayerAction> {
    sorted(g.items.iter().map(LayerAction::from_3mf).collect())
}

/// Akcje płyty w zapisie 3MF; `colors` – kolory filamentów projektu, `multi_objects` – obiekty
/// płyty drukują kilkoma filamentami (malowanie, filamenty obiektów / linii).
///
/// Tryb jak `CustomGCode::Mode` PrusaSlicera / Orca: jeden filament – `SingleExtruder`;
/// kilka filamentów i obiekty jednym – `MultiAsSingle` (przełączenia filamentu na wysokości);
/// obiekty kilkoma – `MultiExtruder` (PrusaSlicer pomija wtedy przełączenia filamentu, a zmiany
/// koloru stosuje do filamentów drukujących powyżej).
pub fn to_3mf(actions: &[LayerAction], colors: &[String], multi_objects: bool) -> PlateGcodes {
    let mode = if colors.len() <= 1 {
        Mode::SingleExtruder
    } else if !multi_objects {
        Mode::MultiAsSingle
    } else {
        Mode::MultiExtruder
    };
    PlateGcodes { items: actions.iter().map(|a| a.to_3mf(colors)).collect(), mode }
}

/// Akcje posortowane wg wysokości (stabilnie – kolejność z pliku przy tej samej wysokości),
/// bez wysokości nieskończonych i ≤ 0 (PrusaSlicer pomija takie akcje).
pub fn sorted(mut actions: Vec<LayerAction>) -> Vec<LayerAction> {
    actions.retain(|a| a.z.is_finite() && a.z > 0.0);
    actions.sort_by(|a, b| a.z.total_cmp(&b.z));
    actions
}

/// Warstwa akcji na wysokości `z` przy górnych krawędziach warstw `tops` (rosnąco): pierwsza
/// warstwa z `z ≤ góra + Z_EPS`; `None` – powyżej ostatniej warstwy.
pub fn layer_of(tops: &[f64], z: f64) -> Option<usize> {
    let i = tops.partition_point(|&t| t + Z_EPS < z);
    (i < tops.len()).then_some(i)
}

/// Akcje przypisane do warstw: jedna na warstwę (jak znacznik na suwaku PrusaSlicera / Orca).
/// Gdy kilka akcji wypada na tę samą warstwę (import, zmiana wysokości warstw), zostaje
/// pierwsza w kolejności wysokości (przy równej – pierwsza z listy), reszta jest pomijana.
/// Wynik: (warstwa, akcja) rosnąco, liczba akcji powyżej ostatniej warstwy, liczba pominiętych.
pub fn per_layer(tops: &[f64], actions: &[LayerAction]) -> (Vec<(usize, LayerAction)>, usize, usize) {
    per_object(&vec![None; tops.len()], tops, actions)
}

/// [`per_layer`] przy druku po obiekcie: `objects[i]` – obiekt warstwy `i` (`None` – druk
/// warstwami). Warstwy kolejnych obiektów to osobne odcinki z Z od nowa, więc akcja na
/// wysokości `z` trafia do warstwy na tej wysokości w każdym obiekcie, który ją osiąga (jak
/// przejścia na inny filament, które silnik cięcia stosuje w każdym obiekcie osobno).
/// PrusaSlicer i OrcaSlicer w trybie po obiekcie pomijają akcje z suwaka w ogóle
/// (`ToolOrdering::assign_custom_gcodes` tylko przy druku warstwami).
/// Akcja jest „powyżej ostatniej warstwy”, gdy nie sięga jej żaden obiekt, i „pominięta”, gdy
/// sięga, ale w każdym obiekcie jej warstwa ma już akcję.
pub fn per_object(
    objects: &[Option<usize>],
    tops: &[f64],
    actions: &[LayerAction],
) -> (Vec<(usize, LayerAction)>, usize, usize) {
    let list = sorted(actions.to_vec());
    let (mut applied, mut reached) = (vec![false; list.len()], vec![false; list.len()]);
    let mut out: Vec<(usize, LayerAction)> = Vec::new();
    let mut start = 0;
    while start < tops.len() {
        let end = (start + 1..tops.len()).find(|&i| objects.get(i) != objects.get(start)).unwrap_or(tops.len());
        let mut last = None;
        for (k, a) in list.iter().enumerate() {
            let Some(li) = layer_of(&tops[start..end], a.z) else { continue };
            reached[k] = true;
            if last != Some(li) {
                last = Some(li);
                applied[k] = true;
                out.push((start + li, a.clone()));
            }
        }
        start = end;
    }
    out.sort_by_key(|(li, _)| *li);
    let beyond = reached.iter().filter(|r| !**r).count();
    let shadowed = reached.iter().zip(&applied).filter(|(r, a)| **r && !**a).count();
    (out, beyond, shadowed)
}

/// Filament wymuszony przez przejścia na inny filament dla każdej warstwy (`None` – bez zmian).
pub fn tool_overrides(tops: &[f64], actions: &[LayerAction], extruders: usize) -> Vec<Option<usize>> {
    let mut out = vec![None; tops.len()];
    let changes: Vec<(usize, usize)> = per_layer(tops, actions)
        .0
        .into_iter()
        .filter_map(|(li, a)| match a.kind {
            ActionKind::ToolChange { extruder } if extruder < extruders => Some((li, extruder)),
            _ => None,
        })
        .collect();
    for (k, &(li, e)) in changes.iter().enumerate() {
        let end = changes.get(k + 1).map_or(tops.len(), |c| c.0);
        for o in &mut out[li..end] {
            *o = Some(e);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(z: f64, kind: ActionKind) -> LayerAction {
        LayerAction { z, kind }
    }

    #[test]
    fn action_applies_to_layer_with_top_at_or_above_z() {
        let tops = [0.2, 0.4, 0.6, 0.8];
        assert_eq!(layer_of(&tops, 0.4), Some(1));
        assert_eq!(layer_of(&tops, 0.40004), Some(1));
        assert_eq!(layer_of(&tops, 0.45), Some(2));
        assert_eq!(layer_of(&tops, 0.0), Some(0));
        assert_eq!(layer_of(&tops, 0.9), None);
    }

    #[test]
    fn tool_changes_cover_layers_up_to_the_next_change() {
        let tops = [0.2, 0.4, 0.6, 0.8, 1.0];
        let a = vec![
            at(0.6, ActionKind::ToolChange { extruder: 1 }),
            at(1.0, ActionKind::ToolChange { extruder: 0 }),
            at(0.4, ActionKind::Pause { message: String::new() }),
            // Filament spoza drukarki – pomijany.
            at(0.8, ActionKind::ToolChange { extruder: 5 }),
        ];
        assert_eq!(tool_overrides(&tops, &a, 2), vec![None, None, Some(1), Some(1), Some(0)]);
    }

    #[test]
    fn one_action_per_layer_first_wins() {
        let tops = [0.2, 0.4, 0.6];
        let a = vec![
            at(0.45, ActionKind::Pause { message: String::new() }),
            at(0.6, ActionKind::Custom { gcode: "G4".into() }),
            at(0.5, ActionKind::ToolChange { extruder: 1 }),
            at(0.0, ActionKind::Template),
            at(9.0, ActionKind::Template),
        ];
        let (kept, beyond, shadowed) = per_layer(&tops, &a);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].0, 2);
        assert!(matches!(kept[0].1.kind, ActionKind::Pause { .. }));
        assert_eq!((beyond, shadowed), (1, 2));
        // Przełączenie przysłonięte pauzą nie działa.
        assert_eq!(tool_overrides(&tops, &a, 2), vec![None, None, None]);
    }

    #[test]
    fn by_object_actions_apply_in_every_object_at_its_height() {
        // Obiekt 3 (wysoki) i obiekt 1 (niski) drukowane po sobie: Z od nowa.
        let tops = [0.2, 0.4, 0.6, 0.8, 0.2, 0.4];
        let objects = [Some(3), Some(3), Some(3), Some(3), Some(1), Some(1)];
        let a = vec![
            at(0.4, ActionKind::Pause { message: String::new() }),
            at(0.35, ActionKind::Template),
            at(0.8, ActionKind::Custom { gcode: "G4".into() }),
            at(2.0, ActionKind::Template),
        ];
        let (kept, beyond, shadowed) = per_object(&objects, &tops, &a);
        let layers: Vec<usize> = kept.iter().map(|k| k.0).collect();
        // Szablon (0.35) na warstwie 0.4 obu obiektów, pauza przysłonięta w obu; G-code przy 0.8
        // tylko w wysokim obiekcie (niski go nie osiąga – nie liczy się jako „powyżej”).
        assert_eq!(layers, vec![1, 3, 5]);
        assert!(matches!(kept[0].1.kind, ActionKind::Template));
        assert!(matches!(kept[2].1.kind, ActionKind::Template));
        assert_eq!((beyond, shadowed), (1, 1));
        // Druk warstwami – jak `per_layer`.
        assert_eq!(per_object(&[None; 4], &tops[..4], &a), per_layer(&tops[..4], &a));
    }

    #[test]
    fn imported_values_are_sanitised() {
        let it = Item {
            print_z: 1.0,
            kind: Kind::ColorChange,
            extruder: 1,
            color: "#ff0000\nM104 S0".into(),
            extra: String::new(),
        };
        assert_eq!(LayerAction::from_3mf(&it).kind, ActionKind::ColorChange { extruder: 0, color: String::new() });
        let ok = Item { color: " #a0b1c2 ".into(), ..it.clone() };
        assert_eq!(LayerAction::from_3mf(&ok).kind, ActionKind::ColorChange { extruder: 0, color: "#A0B1C2".into() });
        let pause = Item { kind: Kind::PausePrint, extra: "a\r\nb".into(), ..it };
        assert_eq!(LayerAction::from_3mf(&pause).kind, ActionKind::Pause { message: "a  b".into() });
        // Zmiana koloru bez koloru: kolor filamentu przy zapisie.
        let c = at(1.0, ActionKind::ColorChange { extruder: 0, color: String::new() });
        assert_eq!(c.to_3mf(&["#123456".to_string()]).color, "#123456");
    }

    #[test]
    fn json_shape_is_flat_and_tagged() {
        let a = at(1.2, ActionKind::ColorChange { extruder: 0, color: "#FF0000".into() });
        let j = serde_json::to_value(&a).unwrap();
        assert_eq!(j, serde_json::json!({"z": 1.2, "kind": "color_change", "extruder": 0, "color": "#FF0000"}));
        let p: LayerAction = serde_json::from_value(serde_json::json!({"z": 2.0, "kind": "pause"})).unwrap();
        assert_eq!(p.kind, ActionKind::Pause { message: String::new() });
        let back: LayerAction = serde_json::from_value(j).unwrap();
        assert_eq!(back, a);
    }

    #[test]
    fn converts_to_and_from_3mf_items() {
        let colors = vec!["#FFFFFF".to_string(), "#0000FF".to_string()];
        let a = vec![
            at(0.6, ActionKind::Pause { message: "Magnets".into() }),
            at(1.0, ActionKind::ColorChange { extruder: 0, color: "#FF0000".into() }),
            at(1.4, ActionKind::ToolChange { extruder: 1 }),
            at(1.8, ActionKind::Custom { gcode: "G4 S1".into() }),
            at(2.0, ActionKind::Template),
        ];
        let g = to_3mf(&a, &colors, false);
        assert_eq!(g.mode, Mode::MultiAsSingle);
        assert_eq!(to_3mf(&a, &colors, true).mode, Mode::MultiExtruder);
        assert_eq!(g.items[2].extruder, 2);
        assert_eq!(g.items[2].color, "#0000FF");
        assert_eq!(g.items[1].extruder, 1);
        assert_eq!(from_3mf(&g), a);
        assert_eq!(to_3mf(&a[..1], &colors[..1], false).mode, Mode::SingleExtruder);
    }
}
