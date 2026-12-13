// SPDX-License-Identifier: AGPL-3.0-or-later
// Bez dodatkowego okna konsoli na Windows w wersji release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    slicer_app_lib::run()
}
