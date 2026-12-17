fn main() {
    // Ikona programu jest wklejana do pliku .exe przez ten skrypt; bez tego wpisu Cargo nie
    // uruchamia go ponownie po podmianie ikon i w programie zostaje stara ikona.
    println!("cargo:rerun-if-changed=icons");
    tauri_build::build()
}
