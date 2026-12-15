// SPDX-License-Identifier: AGPL-3.0-or-later
//! G-code pociętych płyt projektu: po przełączeniu płyty wraca jej wynik bez ponownego cięcia,
//! a eksport i wysyłka zawsze biorą G-code aktywnej płyty (`AppState::gcode`).

use crate::{AppState, CmdResult};
use std::collections::HashMap;
use std::sync::Mutex;
use tauri::State;

/// Wynik cięcia płyty: G-code, skrypty przetwarzania końcowego i metadane paczek
/// (`.gcode.3mf` / `.bgcode`) – wszystko musi wrócić razem po przełączeniu płyty.
type PlateResult = (String, gcode::post_process::PostProcess, Option<gcode::package::PlateMeta>);

/// Wyniki każdej pociętej płyty (numer płyty od 0).
pub(crate) type PlateGcode = Mutex<HashMap<u32, PlateResult>>;

/// Zapamiętuje ostatnio pocięty G-code jako wynik płyty `plate`.
#[tauri::command]
pub fn cache_plate_gcode(state: State<AppState>, plate: u32) -> CmdResult<()> {
    let text =
        state.gcode.lock().map_err(|e| e.to_string())?.clone().ok_or_else(|| i18n::tr!("slice the plate first"))?;
    let post = state.post_process.lock().map_err(|e| e.to_string())?.clone();
    let meta = state.plate_meta.lock().map_err(|e| e.to_string())?.clone();
    state.plate_gcode.lock().map_err(|e| e.to_string())?.insert(plate, (text, post, meta));
    Ok(())
}

/// Przywraca zapamiętany G-code płyty jako bieżący; `false`, gdy płyty nie pocięto.
#[tauri::command]
pub fn use_plate_gcode(state: State<AppState>, plate: u32) -> CmdResult<bool> {
    let Some((text, post, meta)) = state.plate_gcode.lock().map_err(|e| e.to_string())?.get(&plate).cloned() else {
        return Ok(false);
    };
    *state.gcode.lock().map_err(|e| e.to_string())? = Some(text);
    *state.post_process.lock().map_err(|e| e.to_string())? = post;
    *state.plate_meta.lock().map_err(|e| e.to_string())? = meta;
    Ok(true)
}

/// Zapomina wyniki wszystkich płyt (nowy projekt, usunięta płyta).
#[tauri::command]
pub fn clear_plate_gcode(state: State<AppState>) -> CmdResult<()> {
    state.plate_gcode.lock().map_err(|e| e.to_string())?.clear();
    Ok(())
}
