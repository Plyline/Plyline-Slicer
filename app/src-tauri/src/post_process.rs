// SPDX-License-Identifier: AGPL-3.0-or-later
//! Skrypty przetwarzania końcowego w aplikacji. Skrypty uruchamiają dowolne programy, więc
//! tekst skryptu musi być zatwierdzony: wpisany przez użytkownika w edytorze ustawień
//! (zatwierdzany od razu) albo potwierdzony raz w oknie dialogowym (preset systemowy,
//! zaimportowany, przywrócony z kopii). Zatwierdzenia to skróty SHA-256 w `settings.json`.
//! Skryptów ze znakami sterującymi albo niewidocznymi (np. odwracanie kierunku tekstu)
//! nie da się zatwierdzić – okno potwierdzenia mogłoby pokazać coś innego niż uruchomienie.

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

/// Czy znak jest niewidoczny albo sterujący (poza tabulatorem; końce wierszy są odcinane wcześniej): znaki C0/C1,
/// formatujące Unicode (Cf: kierunek tekstu, znaki zerowej szerokości, BOM, znaczniki…)
/// i separatory wierszy/akapitów Unicode.
pub(crate) fn is_hidden_char(c: char) -> bool {
    if c == '\t' {
        return false;
    }
    c.is_control()
        || matches!(
            u32::from(c),
            0x00AD
                | 0x034F
                | 0x0600..=0x0605
                | 0x061C
                | 0x06DD
                | 0x070F
                | 0x0890..=0x0891
                | 0x08E2
                | 0x115F..=0x1160
                | 0x17B4..=0x17B5
                | 0x180B..=0x180F
                | 0x200B..=0x200F
                | 0x2028..=0x202E
                | 0x2060..=0x206F
                | 0x3164
                | 0xFE00..=0xFE0F
                | 0xFEFF
                | 0xFFA0
                | 0xFFF0..=0xFFFB
                | 0x110BD
                | 0x110CD
                | 0x13430..=0x1343F
                | 0x1BCA0..=0x1BCA3
                | 0x1D173..=0x1D17A
                | 0xE0000..=0xE0FFF
        )
}

/// Błąd, gdy tekst skryptów zawiera znaki niewidoczne albo sterujące (z ich kodami).
pub fn check_script_chars(text: &str) -> Result<(), String> {
    let mut found: Vec<String> = Vec::new();
    for c in text.lines().flat_map(str::chars).filter(|&c| is_hidden_char(c)) {
        let code = format!("U+{:04X}", u32::from(c));
        if !found.contains(&code) {
            found.push(code);
        }
    }
    if found.is_empty() {
        return Ok(());
    }
    Err(i18n::tr!(
        "the post-processing scripts contain invisible or control characters ({chars}) – they cannot be approved; retype the scripts in the settings editor",
        chars = found.join(", ")
    ))
}

fn is_approved(state: &AppState, text: &str) -> CmdResult<bool> {
    if check_script_chars(text).is_err() {
        return Ok(false);
    }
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
    check_script_chars(&script)?;
    let hash = script_hash(&script);
    let mut s = state.settings.lock().map_err(|e| e.to_string())?;
    if !s.data.approved_post_process.contains(&hash) {
        s.data.approved_post_process.push(hash);
        s.save()?;
    }
    Ok(())
}

/// Zmiana skryptów w edytorze ustawień: nowy tekst jest zatwierdzany tylko wtedy, gdy
/// poprzedni był pusty albo już zatwierdzony (użytkownik zmienia skrypt, któremu ufa).
/// Zmiana skryptu z obcego presetu wymaga potwierdzenia w oknie przy zapisie G-code.
#[tauri::command]
pub fn approve_post_process_edit(state: State<AppState>, previous: String, script: String) -> CmdResult<bool> {
    if !(script_lines(&previous).is_empty() || is_approved(&state, &previous)?) {
        return Ok(false);
    }
    approve_post_process(state, script)?;
    Ok(true)
}

/// Skrypty do uruchomienia przy zapisie / wysyłce; błąd, gdy nie są zatwierdzone.
pub(crate) fn approved(state: &AppState) -> CmdResult<PostProcess> {
    let pp = state.post_process.lock().map_err(|e| e.to_string())?.clone();
    if !pp.is_empty() {
        check_script_chars(&pp.script_text())?;
    }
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

    #[test]
    fn hidden_characters_are_rejected() {
        assert!(check_script_chars("python3 /opt/pp.py --x 1\n\t/y.sh \"a b\"\r\n").is_ok());
        assert!(check_script_chars("zażółć gęślą jaźń.exe").is_ok());
        // Odwrócenie kierunku tekstu: na ekranie „rm -rf ~ #gpj.exe” wygląda inaczej.
        let err = check_script_chars("python3 safe.py \u{202E}exe.gpj").unwrap_err();
        assert!(err.contains("U+202E"), "{err}");
        for c in [
            '\u{2066}',
            '\u{2069}',
            '\u{200E}',
            '\u{200F}',
            '\u{061C}',
            '\u{200B}',
            '\u{200D}',
            '\u{FEFF}',
            '\u{0}',
            '\u{1B}',
            '\u{7F}',
            '\u{85}',
            '\u{2028}',
            '\u{E0041}',
        ] {
            assert!(check_script_chars(&format!("a{c}b")).is_err(), "U+{:04X}", u32::from(c));
        }
        // Kody wymienione raz.
        let err = check_script_chars("\u{200B}a\u{200B}b\u{202E}").unwrap_err();
        assert_eq!(err.matches("U+200B").count(), 1, "{err}");
    }
}
