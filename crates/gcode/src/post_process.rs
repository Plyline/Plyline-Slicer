// SPDX-License-Identifier: AGPL-3.0-or-later
//! Skrypty przetwarzania końcowego (`post_process`), jak w PrusaSlicerze / OrcaSlicerze.
//!
//! Każdy niepusty wiersz ustawienia to jedno polecenie: program z argumentami (cudzysłowy jak
//! w powłoce), do którego na końcu dopisywana jest ścieżka tymczasowego pliku G-code. Skrypt
//! zmienia plik w miejscu; dopiero po powodzeniu wszystkich skryptów wynik trafia do celu.
//! Zmienne środowiska: `SLIC3R_PP_OUTPUT_NAME` (docelowa nazwa), `SLIC3R_PP_HOST` (`File`
//! albo rodzaj drukarki przy wysyłce) i `SLIC3R_<KLUCZ>` z wartościami konfiguracji.

use config::{Entry, ResolvedConfig, Value};
use std::fs::{File, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Klucz ustawienia ze skryptami.
pub const KEY: &str = "post_process";
/// Najdłuższy dopuszczalny czas jednego skryptu.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(600);
/// Wartość `SLIC3R_PP_HOST` przy zapisie do pliku.
pub const HOST_FILE: &str = "File";
/// Dłuższe wartości konfiguracji nie trafiają do środowiska (limit zmiennej w Windows).
const MAX_ENV_VALUE: usize = 32_000;

/// Skrypty z tekstu ustawienia: niepuste wiersze bez komentarzy `#`.
pub fn script_lines(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_string).collect()
}

/// Dzieli wiersz polecenia na program i argumenty według zasad systemu.
pub fn split_command_line(line: &str) -> Result<Vec<String>, String> {
    split_command_line_with(line, cfg!(windows))
}

/// Dzieli wiersz polecenia jak powłoka. `windows`: tylko cudzysłowy `"…"` grupują, `\"` to
/// cudzysłów, pozostałe `\` są dosłowne (ścieżki). Inaczej (POSIX): `"…"` i `'…'`, a `\` poza
/// apostrofami wyłącza specjalne znaczenie następnego znaku.
pub fn split_command_line_with(line: &str, windows: bool) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    // Czy bieżący argument istnieje (także pusty, np. `""`).
    let mut started = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {
                if started {
                    out.push(std::mem::take(&mut cur));
                    started = false;
                }
            }
            '"' => {
                started = true;
                loop {
                    match chars.next() {
                        None => return Err(i18n::tr!("unterminated quote")),
                        Some('"') => break,
                        Some('\\') if windows => {
                            if chars.peek() == Some(&'"') {
                                cur.push('"');
                                chars.next();
                            } else {
                                cur.push('\\');
                            }
                        }
                        Some('\\') => match chars.peek() {
                            Some(&n @ ('"' | '\\' | '$' | '`')) => {
                                cur.push(n);
                                chars.next();
                            }
                            _ => cur.push('\\'),
                        },
                        Some(ch) => cur.push(ch),
                    }
                }
            }
            '\'' if !windows => {
                started = true;
                loop {
                    match chars.next() {
                        None => return Err(i18n::tr!("unterminated quote")),
                        Some('\'') => break,
                        Some(ch) => cur.push(ch),
                    }
                }
            }
            '\\' if windows => {
                started = true;
                if chars.peek() == Some(&'"') {
                    cur.push('"');
                    chars.next();
                } else {
                    cur.push('\\');
                }
            }
            '\\' => {
                started = true;
                match chars.next() {
                    Some(n) => cur.push(n),
                    None => cur.push('\\'),
                }
            }
            c => {
                started = true;
                cur.push(c);
            }
        }
    }
    if started {
        out.push(cur);
    }
    Ok(out)
}

/// Nazwa zmiennej środowiska dla klucza konfiguracji: `SLIC3R_` + wielkie litery.
pub fn env_name(key: &str) -> String {
    let k: String = key.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' }).collect();
    format!("SLIC3R_{k}")
}

fn env_value(v: &Value) -> String {
    match v {
        // Listy (wartości dla ekstruderów) jak w PrusaSlicerze: po przecinku.
        Value::List(items) => items.iter().map(env_value).collect::<Vec<_>>().join(","),
        Value::Bool(b) => (if *b { "1" } else { "0" }).to_string(),
        other => other.to_string(),
    }
}

/// Zmienne `SLIC3R_<KLUCZ>` dla wszystkich ustawień konfiguracji.
pub fn config_env(cfg: &ResolvedConfig) -> Vec<(String, String)> {
    cfg.entries
        .iter()
        .map(|(k, e)| {
            let v = match e {
                Entry::Global(r) => env_value(&r.value),
                Entry::PerExtruder(rs) => rs.iter().map(|r| env_value(&r.value)).collect::<Vec<_>>().join(","),
            };
            (env_name(k), v)
        })
        .filter(|(_, v)| !v.contains('\0') && v.len() <= MAX_ENV_VALUE)
        .collect()
}

/// Skrypty do uruchomienia z ich środowiskiem.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PostProcess {
    /// Polecenia (wiersze ustawienia).
    pub scripts: Vec<String>,
    /// Dodatkowe zmienne środowiska (`SLIC3R_<KLUCZ>`).
    pub env: Vec<(String, String)>,
    pub timeout: Duration,
}

impl PostProcess {
    pub fn new(scripts: Vec<String>, env: Vec<(String, String)>) -> Self {
        PostProcess { scripts, env, timeout: DEFAULT_TIMEOUT }
    }

    /// Skrypty i środowisko z konfiguracji (bez skryptów – pusty).
    pub fn from_config(cfg: &ResolvedConfig) -> Self {
        let text = cfg.get(KEY).and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        let scripts = script_lines(&text);
        if scripts.is_empty() {
            return PostProcess::default();
        }
        PostProcess::new(scripts, config_env(cfg))
    }

    pub fn is_empty(&self) -> bool {
        self.scripts.is_empty()
    }

    /// Tekst skryptów (wiersze złączone `\n`) – do pokazania i zatwierdzenia.
    pub fn script_text(&self) -> String {
        self.scripts.join("\n")
    }

    /// Uruchamia kolejno wszystkie skrypty na pliku `gcode` (zmienianym w miejscu).
    pub fn run_on_file(&self, gcode: &Path, output_name: &str, host: &str) -> Result<(), String> {
        for script in &self.scripts {
            run_one(script, gcode, output_name, host, &self.env, self.timeout)?;
            if !gcode.is_file() {
                return Err(i18n::tr!("post-processing script `{script}` removed the G-code file", script = script));
            }
        }
        Ok(())
    }

    /// Przetwarza G-code w pliku tymczasowym i zwraca wynik (np. do wysłania na drukarkę).
    pub fn process_bytes(&self, gcode: &[u8], output_name: &str, host: &str) -> Result<Vec<u8>, String> {
        if self.is_empty() {
            return Ok(gcode.to_vec());
        }
        let dir = PrivateDir::new()?;
        let tmp = TempFile::create(&dir.0, gcode)?;
        self.run_on_file(&tmp.0, output_name, host)?;
        std::fs::read(&tmp.0).map_err(|e| format!("{}: {e}", tmp.0.display()))
    }

    /// Zapisuje G-code do `dest` po przetworzeniu skryptami. Przy błędzie skryptu plik
    /// docelowy nie powstaje (ani nie jest nadpisywany). Plik roboczy powstaje obok celu
    /// (zamiana nazwy jest wtedy atomowa), a gdy się nie da – w prywatnym katalogu tymczasowym.
    pub fn export(&self, gcode: &[u8], dest: &Path) -> Result<(), String> {
        if self.is_empty() {
            return std::fs::write(dest, gcode).map_err(|e| format!("{}: {e}", dest.display()));
        }
        let parent = match dest.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => PathBuf::from("."),
        };
        let mut private = None;
        let tmp = match TempFile::create(&parent, gcode) {
            Ok(t) => t,
            Err(_) => {
                let dir = private.insert(PrivateDir::new()?);
                TempFile::create(&dir.0, gcode)?
            }
        };
        self.run_on_file(&tmp.0, &dest.display().to_string(), HOST_FILE)?;
        if std::fs::rename(&tmp.0, dest).is_err() {
            // Inny dysk – kopia.
            std::fs::copy(&tmp.0, dest).map_err(|e| format!("{}: {e}", dest.display()))?;
        }
        Ok(())
    }
}

/// Losowa liczba do nazw plików tymczasowych (losowe klucze `RandomState` z biblioteki
/// standardowej, licznik, czas i numer procesu).
fn random_token() -> u64 {
    static N: AtomicU64 = AtomicU64::new(0);
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(N.fetch_add(1, Ordering::Relaxed));
    h.write_u32(std::process::id());
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    h.write_u128(nanos);
    h.finish()
}

/// Tworzy nowy plik (nigdy istniejący ani dowiązanie – `create_new`), w Unixie z prawami 0600.
pub fn create_new_file(path: &Path) -> std::io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
}

/// Nowy plik o losowej nazwie `.plyline-pp-<losowe><ext>` w `dir`; przy kolizji – inna nazwa.
pub fn create_temp_in(dir: &Path, ext: &str) -> std::io::Result<(PathBuf, File)> {
    for _ in 0..64 {
        let path = dir.join(format!(".plyline-pp-{:016x}{ext}", random_token()));
        match create_new_file(&path) {
            Ok(f) => return Ok((path, f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "no free temporary file name"))
}

/// Prywatny katalog tymczasowy (`create_dir`, w Unixie 0700) usuwany przy porzuceniu.
struct PrivateDir(PathBuf);

impl PrivateDir {
    fn new() -> Result<Self, String> {
        let base = std::env::temp_dir();
        for _ in 0..64 {
            let dir = base.join(format!("plyline-pp-{:016x}", random_token()));
            #[cfg_attr(not(unix), allow(unused_mut))]
            let mut builder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&dir) {
                Ok(()) => return Ok(PrivateDir(dir)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("{}: {e}", dir.display())),
            }
        }
        Err(i18n::tr!("cannot create a temporary folder in {dir}", dir = base.display()))
    }
}

impl Drop for PrivateDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Plik tymczasowy usuwany przy porzuceniu.
struct TempFile(PathBuf);

impl TempFile {
    /// Nowy plik `.gcode` w `dir` z treścią `data`.
    fn create(dir: &Path, data: &[u8]) -> Result<Self, String> {
        let (path, mut f) = create_temp_in(dir, ".gcode").map_err(|e| format!("{}: {e}", dir.display()))?;
        let tmp = TempFile(path);
        f.write_all(data).and_then(|()| f.flush()).map_err(|e| format!("{}: {e}", tmp.0.display()))?;
        Ok(tmp)
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Ostatnie wiersze wyjścia skryptu (do komunikatu o błędzie).
fn tail(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim_end).filter(|l| !l.is_empty()).collect();
    let mut s = lines[lines.len().saturating_sub(8)..].join("\n");
    if s.len() > 1500 {
        let mut cut = s.len() - 1500;
        while !s.is_char_boundary(cut) {
            cut += 1;
        }
        s = format!("…{}", &s[cut..]);
    }
    s
}

fn run_one(
    script: &str,
    gcode: &Path,
    output_name: &str,
    host: &str,
    env: &[(String, String)],
    timeout: Duration,
) -> Result<(), String> {
    let fail = |error: String| i18n::tr!("post-processing script `{script}`: {error}", script = script, error = error);
    let mut args = split_command_line(script).map_err(fail)?;
    if args.is_empty() {
        return Ok(());
    }
    let program = args.remove(0);
    // Wyjście skryptu do nowego pliku obok G-code: bez ryzyka zablokowania potoku.
    let log_dir = gcode.parent().unwrap_or(Path::new("."));
    let (log_path, log) = create_temp_in(log_dir, ".log").map_err(|e| fail(format!("{}: {e}", log_dir.display())))?;
    let _log_guard = TempFile(log_path.clone());
    let log_err = log.try_clone().map_err(|e| fail(e.to_string()))?;
    let mut cmd = Command::new(&program);
    cmd.args(&args)
        .arg(gcode)
        .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .env("SLIC3R_PP_OUTPUT_NAME", output_name)
        .env("SLIC3R_PP_HOST", host)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(log_err);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Bez migającego okna konsoli.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child =
        cmd.spawn().map_err(|e| fail(i18n::tr!("cannot start `{program}`: {error}", program = program, error = e)))?;
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(fail(i18n::tr!("timed out after {s} s", s = timeout.as_secs_f64().ceil() as u64)));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return Err(fail(e.to_string())),
        }
    };
    if !status.success() {
        let output = String::from_utf8_lossy(&std::fs::read(&log_path).unwrap_or_default()).into_owned();
        let code = status.code().map(|c| c.to_string()).unwrap_or_else(|| "?".into());
        let mut msg = i18n::tr!("exited with code {code}", code = code);
        let out = tail(&output);
        if !out.is_empty() {
            msg.push_str(":\n");
            msg.push_str(&out);
        }
        return Err(fail(msg));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split_unix(s: &str) -> Vec<String> {
        split_command_line_with(s, false).unwrap()
    }
    fn split_win(s: &str) -> Vec<String> {
        split_command_line_with(s, true).unwrap()
    }

    #[test]
    fn splits_like_a_posix_shell() {
        assert_eq!(split_unix("python3 /opt/pp.py --x 1"), ["python3", "/opt/pp.py", "--x", "1"]);
        assert_eq!(split_unix(r#"  "/my dir/run" 'a b'  c"d e"f "#), ["/my dir/run", "a b", "cd ef"]);
        assert_eq!(split_unix(r#"echo "a \"q\" \\ \n" 'x\y' a\ b"#), ["echo", r#"a "q" \ \n"#, r"x\y", "a b"]);
        assert_eq!(split_unix(r#"prog "" ''"#), ["prog", "", ""]);
        assert!(split_unix("   ").is_empty());
        assert!(split_command_line_with("prog \"open", false).is_err());
        assert!(split_command_line_with("prog 'open", false).is_err());
    }

    #[test]
    fn splits_like_windows() {
        assert_eq!(
            split_win(r#""C:\Program Files\Python\python.exe" C:\scripts\pp.py --name "a b""#),
            [r"C:\Program Files\Python\python.exe", r"C:\scripts\pp.py", "--name", "a b"]
        );
        // Apostrof nie grupuje (np. w nazwie katalogu), `\"` to cudzysłów.
        assert_eq!(
            split_win(r#"C:\O'Brien\x.exe 'a b' "say \"hi\"""#),
            [r"C:\O'Brien\x.exe", "'a", "b'", r#"say "hi""#]
        );
        assert!(split_command_line_with("\"C:\\open", true).is_err());
    }

    #[test]
    fn script_lines_skip_blanks_and_comments() {
        assert_eq!(script_lines("\n  a.exe x \r\n# comment\n\nb.sh\n"), ["a.exe x", "b.sh"]);
    }

    #[test]
    fn env_names_and_values() {
        assert_eq!(env_name("layer_height"), "SLIC3R_LAYER_HEIGHT");
        assert_eq!(env_value(&Value::List(vec![Value::Float(0.4), Value::Float(0.6)])), "0.4,0.6");
        assert_eq!(env_value(&Value::Bool(true)), "1");
    }

    #[test]
    fn temp_files_are_new_and_never_reuse_existing_paths() {
        let dir = PrivateDir::new().unwrap();
        let existing = dir.0.join("taken.gcode");
        std::fs::write(&existing, "keep").unwrap();
        let err = create_new_file(&existing).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(&existing).unwrap(), "keep");

        let (a, _) = create_temp_in(&dir.0, ".gcode").unwrap();
        let (b, _) = create_temp_in(&dir.0, ".gcode").unwrap();
        assert_ne!(a, b);
        assert!(a.file_name().unwrap().to_string_lossy().starts_with(".plyline-pp-"));
        let t = TempFile::create(&dir.0, b"G28\n").unwrap();
        assert_eq!(std::fs::read(&t.0).unwrap(), b"G28\n");
        let p = t.0.clone();
        drop(t);
        assert!(!p.exists());
        let d = dir.0.clone();
        drop(dir);
        assert!(!d.exists());
    }

    #[cfg(unix)]
    #[test]
    fn temp_file_does_not_follow_symlinks_and_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = PrivateDir::new().unwrap();
        assert_eq!(std::fs::metadata(&dir.0).unwrap().permissions().mode() & 0o777, 0o700);
        let target = dir.0.join("target");
        std::fs::write(&target, "keep").unwrap();
        let link = dir.0.join("link.gcode");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(create_new_file(&link).is_err());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
        let (p, _) = create_temp_in(&dir.0, ".gcode").unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn tail_keeps_last_lines() {
        let text: String = (0..20).map(|i| format!("line {i}\n")).collect();
        assert_eq!(tail(&text).lines().count(), 8);
        assert!(tail(&text).ends_with("line 19"));
    }
}
