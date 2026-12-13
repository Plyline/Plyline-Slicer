# Slicer (nazwa robocza)

Open source'owy slicer do druku 3D FDM: Rust + Tauri 2 + Svelte 5 + Three.js, licencja AGPL-3.0.

> **Stan:** faza 0, czyli fundamenty. Działa system presetów (dziedziczenie, kompatybilność, stos nadpisań, formuły), wczytywanie STL, CLI i szkielet aplikacji desktopowej. Cięcia jeszcze nie ma. Plan całości jest w [PLAN.md](PLAN.md), a mapa modułów w [SPIS-SYSTEMU.md](SPIS-SYSTEMU.md).

## Struktura

```
crates/
  core-geom   geometria 2D/3D (współrzędne całkowite w nm dla warstw)
  mesh        siatki trójkątów, wczytywanie STL, kontrola szczelności
  config      schemat ustawień, presety, dziedziczenie, stos nadpisań, formuły
  cli         slicer-cli
app/          aplikacja desktopowa (Tauri 2 + SvelteKit/Svelte 5 + Three.js)
profiles/     presety systemowe (drukarki, filamenty, procesy)
```

## Wymagania

- Rust 1.85+ (edycja 2024)
- Node.js 20+ i npm
- Windows: WebView2 (jest w Windows 10/11) i Build Tools for Visual Studio (MSVC)
- Linux: zależności Tauri, patrz <https://v2.tauri.app/start/prerequisites/>

## Uruchomienie

Polecenia działają w PowerShell, cmd i bash. W Windows PowerShell 5.1 nie ma `&&`: każde polecenie wpisz w osobnej linii albo rozdziel je znakiem `;`.

```powershell
# testy rdzenia
cargo test --workspace

# CLI (binarka `slicer-cli`, pakiet `cli`)
cargo run -p cli -- presets list
cargo run -p cli -- presets validate
cargo run -p cli -- presets compatible --printer prusa.mk4s.0.4
cargo run -p cli -- config --printer creality.k1.0.4 --filament generic.filament.petg --process generic.process.0.20.0.4 --set layer_height=0.24
cargo run -p cli -- mesh model.stl

# cięcie STL do G-code (model ustawiany na środku stołu)
cargo run --release -p cli -- slice model.stl --printer prusa.mk4s.0.4 --filament generic.filament.pla --process generic.process.0.20.0.4 -o model.gcode
cargo run --release -p cli -- slice model.stl --printer creality.k1.0.4 --filament generic.filament.petg --process generic.process.0.20.0.4 --set sparse_infill_density=20 --set brim_type=outer

# aplikacja desktopowa, tryb deweloperski (wymaga Node.js)
cd app
npm install
npx tauri dev

# aplikacja desktopowa, wydanie: exe w target\release\slicer-app.exe (bez instalatora)
cd app
npx tauri build --no-bundle
```

Pakiet nazywa się `slicer-app`, a nie `slicer`, bo `slicer` to crate silnika cięcia. Samo `cargo run` nie zadziała, bo workspace ma dwie binarki. Aplikację uruchamiaj przez `npx tauri dev` albo `npx tauri build`, które budują też frontend. `cargo run --bin slicer-app` w trybie debug oczekuje działającego serwera Vite.

W trybie deweloperskim aplikacja czyta presety bezpośrednio z `profiles/`. Presety użytkownika zapisuje w katalogu danych aplikacji (`%APPDATA%\dev.slicer.app\profiles` na Windows).

## Presety

Każdy preset to jeden plik JSON z polami `id`, `type` (`printer_model` | `printer` | `filament` | `process`) i `name`. Opcjonalnie dochodzą:
- `inherits`: dziedziczenie po jednym rodzicu,
- `instantiable: false`: preset bazowy, którego nie ma na listach wyboru,
- `tags`: tagi drukarki, np. `vendor:prusa`, `nozzle:0.4`,
- `compatible`: warunek kompatybilności filamentu lub procesu z drukarką,
- `settings`: wartości ustawień,
- `overrides`: nadpisania z poziomu filamentu, np. retrakcja.

```json
{
  "schema": 1,
  "id": "generic.process.0.20.0.4",
  "type": "process",
  "name": "0.20mm Standard @0.4",
  "inherits": "fdm.process.common",
  "compatible": "nozzle_diameter[0] == 0.4",
  "settings": { "layer_height": 0.2, "top_shell_layers": 5 }
}
```

Wartości liczbowe mogą być formułami, np. `"line_width": "=nozzle_diameter[0] * 1.125"`. Wszystkie klucze, typy, zakresy i wartości domyślne są opisane w [`crates/config/schema/settings.json`](crates/config/schema/settings.json).

Kolejność rozwiązywania wartości, od najważniejszej: zmiany użytkownika → proces → `overrides` filamentu → filament → drukarka → wartości domyślne ze schematu.

Obecne presety startowe mają **wartości orientacyjne** (`verified: false`). W fazie 2 zastąpi je import z profili producentów.

## Licencja

[AGPL-3.0-or-later](LICENSE). Informacje o wykorzystanych materiałach stron trzecich są w [NOTICE](NOTICE).
