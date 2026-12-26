// SPDX-License-Identifier: AGPL-3.0-or-later
//! Nowy, zweryfikowany EXE działa najpierw jako pomocnik. Nie wymaga podniesienia uprawnień.
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

const EXPECTED: &str = "PLYLINE_EXPECTED_VERSION";
const TRIAL: &str = "PLYLINE_TRIAL";
const RESUME: &str = "PLYLINE_RESUME";

pub fn resume() -> Option<u128> {
    std::env::var(RESUME).ok()?.parse().ok()
}

fn helper_name(session: u128) -> String {
    format!("plyline-next-{session}.exe")
}

pub fn acknowledge(session: u128) -> io::Result<()> {
    let exe = std::env::current_exe()?;
    if std::env::var_os(TRIAL).is_some() {
        let marker = exe.with_file_name(format!("plyline-{session}.ready"));
        fs::write(marker, [])?;
    }
    let helper = exe.with_file_name(helper_name(session));
    std::thread::spawn(move || {
        for _ in 0..50 {
            if fs::remove_file(&helper).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    });
    Ok(())
}

pub fn launch(bytes: &[u8], session: u128, version: &str) -> io::Result<()> {
    let exe = std::env::current_exe()?;
    if exe.file_name().and_then(|n| n.to_str()) != Some("plyline.exe") {
        return Err(io::Error::other("Expected plyline.exe"));
    }
    let helper = exe.with_file_name(helper_name(session));
    let temp = helper.with_extension("download");
    let mut file = fs::File::create_new(&temp)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, &helper)?;
        Command::new(&helper)
            .arg("--apply-plyline-update")
            .env(RESUME, session.to_string())
            .env(EXPECTED, version)
            .env_remove("PLYLINE_ROLLBACK")
            .env_remove(TRIAL)
            .spawn()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
        let _ = fs::remove_file(helper);
    }
    result
}

fn replace(from: &Path, to: &Path) -> io::Result<()> {
    // Windows blokuje zastąpienie EXE do chwili zakończenia poprzedniego procesu.
    for _ in 0..100 {
        if fs::rename(from, to).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    fs::rename(from, to)
}

fn trial(exe: &Path, session: u128) -> io::Result<()> {
    let mut child = Command::new(exe).env(TRIAL, "1").spawn()?;
    let marker = exe.with_file_name(format!("plyline-{session}.ready"));
    for _ in 0..1200 {
        if marker.is_file() {
            let _ = fs::remove_file(marker);
            return Ok(());
        }
        if child.try_wait()?.is_some() {
            return Err(io::Error::other("Startup failed"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    child.kill()?;
    child.wait()?;
    Err(io::Error::other("Startup timed out"))
}

fn swap(helper: &Path, exe: &Path, start: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    let backup = exe.with_extension("previous");
    let staged = exe.with_extension("swap");
    // Twarde dowiązania pozostawiają oryginalny plik na miejscu aż do atomowej podmiany.
    fs::hard_link(exe, &backup)?;
    let mut file = fs::File::create_new(&staged).inspect_err(|_| {
        let _ = fs::remove_file(&backup);
    })?;
    let result = (|| {
        io::copy(&mut fs::File::open(helper)?, &mut file)?;
        file.sync_all()?;
        drop(file);
        replace(&staged, exe)
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&backup);
        let _ = fs::remove_file(&staged);
        return Err(e);
    }
    if let Err(e) = start(exe) {
        replace(&backup, exe)?;
        return Err(e);
    }
    let _ = fs::remove_file(backup);
    Ok(())
}

pub fn run_helper() -> bool {
    if !cfg!(all(windows, target_arch = "x86_64"))
        || std::env::args_os().nth(1).as_deref() != Some("--apply-plyline-update".as_ref())
    {
        return false;
    }
    let Ok(helper) = std::env::current_exe() else { return true };
    let Some(session) = resume() else { return true };
    if helper.file_name().and_then(|n| n.to_str()) == Some(helper_name(session).as_str()) {
        let exe = helper.with_file_name("plyline.exe");
        if std::env::var(EXPECTED).as_deref() != Ok(super::VERSION)
            || swap(&helper, &exe, |p| trial(p, session)).is_err()
        {
            let _ = Command::new(exe).env("PLYLINE_ROLLBACK", "1").spawn();
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn commit_or_rollback() {
        let dir = std::env::temp_dir().join(format!("plyline-swap-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("plyline.exe");
        let helper = dir.join(helper_name(123));
        fs::write(&exe, "old").unwrap();
        fs::write(&helper, "new").unwrap();
        assert!(
            swap(&helper, &exe, |path| {
                assert_eq!(fs::read(path)?, b"new");
                Err(io::Error::other("startup"))
            })
            .is_err()
        );
        assert_eq!(fs::read(&exe).unwrap(), b"old");
        swap(&helper, &exe, |_| Ok(())).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new");
        fs::remove_file(exe).unwrap();
        fs::remove_file(helper).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
