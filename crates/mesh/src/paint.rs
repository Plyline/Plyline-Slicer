// SPDX-License-Identifier: AGPL-3.0-or-later
//! Malowanie trójkątów siatki: szew i podpory (wymuszone / zablokowane).
//!
//! Stan każdego trójkąta jak `EnforcerBlockerType` w PrusaSlicerze: 0 – brak,
//! 1 – wymuszone (enforcer), 2 – zablokowane (blocker). W 3MF zapisywany jako
//! tekst `TriangleSelector` (atrybuty `slic3rpe:custom_supports` / `slic3rpe:custom_seam`
//! PrusaSlicera i `paint_supports` / `paint_seam` OrcaSlicera / Bambu Studio).

/// Brak malowania.
pub const NONE: u8 = 0;
/// Wymuszone (szew tutaj / podpory tutaj).
pub const ENFORCER: u8 = 1;
/// Zablokowane (bez szwu / bez podpór).
pub const BLOCKER: u8 = 2;

/// Pomalowane trójkąty jednej siatki; indeks = numer trójkąta w `TriangleMesh::triangles`.
/// Wektory mogą być krótsze niż liczba trójkątów (brakujące = [`NONE`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FacetPaint {
    pub seam: Vec<u8>,
    pub support: Vec<u8>,
}

impl FacetPaint {
    pub fn is_empty(&self) -> bool {
        self.seam.iter().all(|&s| s == NONE) && self.support.iter().all(|&s| s == NONE)
    }

    pub fn seam(&self, tri: usize) -> u8 {
        self.seam.get(tri).copied().unwrap_or(NONE)
    }

    pub fn support(&self, tri: usize) -> u8 {
        self.support.get(tri).copied().unwrap_or(NONE)
    }

    /// Ustawia stan trójkąta (wydłuża wektor w razie potrzeby).
    pub fn set(list: &mut Vec<u8>, tri: usize, state: u8) {
        if tri >= list.len() {
            if state == NONE {
                return;
            }
            list.resize(tri + 1, NONE);
        }
        list[tri] = state;
    }
}

/// Odczytuje tekst `TriangleSelector` (PrusaSlicer / Orca) jednego trójkąta.
///
/// Trójkąt podzielony na mniejsze (pędzel w tamtych programach dzieli trójkąty) jest
/// przybliżany w całości: dostaje ten pomalowany stan, który zajmuje większą część
/// trójkąta, jeśli pomalowano jakąkolwiek jego część. Stany powyżej 2 (numery filamentów
/// z malowania kolorów) są pomijane.
pub fn decode(text: &str) -> u8 {
    // Pierwszy półbajt strumienia to ostatni znak tekstu.
    let nibbles: Vec<u8> = text.trim().chars().rev().filter_map(|c| c.to_digit(16)).map(|d| d as u8).collect();
    let mut share = [0.0f64; 3];
    let mut pos = 0;
    // Drzewo podziału: (waga węzła), przeglądane w głąb jak w `TriangleSelector::deserialize`.
    let mut stack: Vec<f64> = vec![1.0];
    while let Some(weight) = stack.pop() {
        let Some(&code) = nibbles.get(pos) else { break };
        pos += 1;
        let split_sides = code & 0b11;
        if split_sides == 0 {
            let state = if code & 0b1100 == 0b1100 {
                let Some(&next) = nibbles.get(pos) else { break };
                pos += 1;
                next as usize + 3
            } else {
                (code >> 2) as usize
            };
            if state < share.len() {
                share[state] += weight;
            }
        } else {
            let children = split_sides as usize + 1;
            for _ in 0..children {
                stack.push(weight / children as f64);
            }
        }
    }
    match (share[ENFORCER as usize], share[BLOCKER as usize]) {
        (e, b) if e <= 0.0 && b <= 0.0 => NONE,
        (e, b) if e >= b => ENFORCER,
        _ => BLOCKER,
    }
}

/// Tekst `TriangleSelector` niepodzielonego trójkąta w danym stanie (`None` dla [`NONE`]).
pub fn encode(state: u8) -> Option<&'static str> {
    match state {
        ENFORCER => Some("4"),
        BLOCKER => Some("8"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_triangles() {
        assert_eq!(decode("4"), ENFORCER);
        assert_eq!(decode("8"), BLOCKER);
        assert_eq!(decode("0"), NONE);
        assert_eq!(decode(""), NONE);
        assert_eq!(decode(encode(ENFORCER).unwrap()), ENFORCER);
        assert_eq!(decode(encode(BLOCKER).unwrap()), BLOCKER);
        assert_eq!(encode(NONE), None);
    }

    #[test]
    fn split_triangle_takes_larger_painted_share() {
        // Podział na 4 (kod 3: trzy boki), dzieci: blocker, enforcer, enforcer, brak.
        // Strumień: 3, 8, 4, 4, 0 → tekst odwrócony.
        assert_eq!(decode("04483"), ENFORCER);
        // Jedno dziecko z blockerem, reszta pusta.
        assert_eq!(decode("00083"), BLOCKER);
        // Stan filamentu 4 (0b1100 + 1) – pomijany.
        assert_eq!(decode("1C"), NONE);
    }
}
