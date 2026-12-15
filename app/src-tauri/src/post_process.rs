// SPDX-License-Identifier: AGPL-3.0-or-later
//! Skrypty przetwarzania końcowego w aplikacji. Skrypty uruchamiają dowolne programy, więc
//! tekst skryptu musi być zatwierdzony: wpisany przez użytkownika w edytorze ustawień
//! (zatwierdzany od razu) albo potwierdzony raz w oknie dialogowym (preset systemowy,
//! zaimportowany, przywrócony z kopii). Zatwierdzenia to skróty SHA-256 w `settings.json`.

use crate::{AppState, CmdResult};
use gcode::post_process::{PostProcess, script_lines};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::State;

/// Skrót tekstu skryptów (po odrzuceniu pustych wierszy, komentarzy i spacji na brzegach).
pub fn script_hash(text: &str) -> String {
    let normalized = script_lines(text).join("\n");
    Sha256::digest(normalized.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn is_approved(state: &AppState, text: &str) -> CmdResult<bool> {
    let hash = script_hash(text);
    Ok(state.settings.lock().map_err(|e| e.to_string())?.data.approved_post_process.contains(&hash))
}

#[derive(Serialize)]
pub struct PostProcessCheck {
    /// Skrypty ostatnio pociętej płyty (wiersze).
    script: String,
    approved: bool,
}

/// Skrypty ostatnio pociętej płyty i czy są zatwierdzone; `None` – brak skryptów.
#[tauri::command]
pub fn post_process_check(state: State<AppState>) -> CmdResult<Option<PostProcessCheck>> {
    let pp = state.post_process.lock().map_err(|e| e.to_string())?.clone();
    if pp.is_empty() {
        return Ok(None);
    }
    let script = pp.script_text();
    let approved = is_approved(&state, &script)?;
    Ok(Some(PostProcessCheck { script, approved }))
}

/// Zatwierdza tekst skryptów (wpisany w edytorze albo potwierdzony przez użytkownika).
#[tauri::command]
pub fn approve_post_process(state: State<AppState>, script: String) -> CmdResult<()> {
    if script_lines(&script).is_empty() {
        return Ok(());
    }
    let hash = script_hash(&script);
    let mut s = state.settings.lock().map_err(|e| e.to_string())?;
    if !s.data.approved_post_process.contains(&hash) {
        s.data.approved_post_process.push(hash);
        s.save()?;
    }
    Ok(())
}

/// Skrypty do uruchomienia przy zapisie / wysyłce; błąd, gdy nie są zatwierdzone.
pub(crate) fn approved(state: &AppState) -> CmdResult<PostProcess> {
    let pp = state.post_process.lock().map_err(|e| e.to_string())?.clone();
    if !pp.is_empty() && !is_approved(state, &pp.script_text())? {
        return Err(i18n::tr!("the post-processing scripts have not been confirmed – confirm them before saving"));
    }
    Ok(pp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_ignores_blank_lines_and_comments() {
        let a = script_hash("python3 /x.py\n\n# note\n  /y.sh  \n");
        assert_eq!(a, script_hash("python3 /x.py\n/y.sh"));
        assert_ne!(a, script_hash("python3 /x.py\n/z.sh"));
        assert_eq!(a.len(), 64);
    }
}
