// SPDX-License-Identifier: AGPL-3.0-or-later
//! Podpisy Ed25519 indeksu aktualizacji presetów (`profiles-index.json.sig`).
//!
//! Suma SHA-256 archiwum pochodzi z indeksu, więc o autentyczności decyduje podpis indeksu:
//! wydanie podpisuje bajty indeksu kluczem prywatnym opiekuna (sekret w CI), aplikacja sprawdza
//! podpis kluczami publicznymi wbudowanymi w program (`profiles/update-keys.pub`) **przed**
//! odczytaniem indeksu. Archiwa są chronione sumami SHA-256 z podpisanego indeksu.
//!
//! Formaty (tekst, jeden wpis w wierszu, `#` – komentarz):
//! - klucz publiczny: `plyline-ed25519-pub <base64 32 B> [komentarz]` (plik może mieć 0..n kluczy),
//! - klucz prywatny: `plyline-ed25519-secret <base64 32 B ziarna>`,
//! - podpis: `plyline-ed25519-sig <id klucza> <base64 64 B>` (kilka wierszy – kilka kluczy,
//!   np. przy wymianie klucza; wystarczy jeden poprawny).
//!
//! Identyfikator klucza to pierwsze 8 bajtów SHA-256 klucza publicznego (16 znaków hex).

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};

pub const PUBLIC_TAG: &str = "plyline-ed25519-pub";
pub const SECRET_TAG: &str = "plyline-ed25519-secret";
pub const SIG_TAG: &str = "plyline-ed25519-sig";
/// Największy plik podpisu.
pub const MAX_SIG_SIZE: u64 = 16 * 1024;

/// Zaufany klucz publiczny.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicKey {
    pub id: String,
    key: VerifyingKey,
}

impl PublicKey {
    pub fn from_bytes(bytes: &[u8; 32]) -> Result<Self, String> {
        let key = VerifyingKey::from_bytes(bytes).map_err(|e| e.to_string())?;
        Ok(PublicKey { id: key_id(bytes), key })
    }

    /// Wiersz pliku kluczy publicznych.
    pub fn to_line(&self, comment: &str) -> String {
        let c = comment.replace(['\r', '\n'], " ");
        format!("{PUBLIC_TAG} {} {}", B64.encode(self.key.as_bytes()), c).trim_end().to_string()
    }
}

/// Klucz prywatny (ziarno Ed25519).
pub struct SecretKey(SigningKey);

impl SecretKey {
    /// Klucz z 32 losowych bajtów.
    pub fn from_seed(seed: &[u8; 32]) -> Self {
        SecretKey(SigningKey::from_bytes(seed))
    }

    pub fn public(&self) -> PublicKey {
        let bytes = self.0.verifying_key().to_bytes();
        PublicKey { id: key_id(&bytes), key: self.0.verifying_key() }
    }

    /// Zawartość pliku klucza prywatnego.
    pub fn to_file(&self) -> String {
        format!(
            "# Plyline preset update signing key (SECRET – never commit it)\n# public key id {}\n{SECRET_TAG} {}\n",
            self.public().id,
            B64.encode(self.0.to_bytes())
        )
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        for line in lines(text) {
            let mut it = line.split_whitespace();
            if it.next() == Some(SECRET_TAG) {
                let raw = it.next().ok_or_else(|| i18n::tr!("Invalid signing key file"))?;
                let bytes = decode_fixed::<32>(raw).ok_or_else(|| i18n::tr!("Invalid signing key file"))?;
                return Ok(SecretKey::from_seed(&bytes));
            }
        }
        Err(i18n::tr!("Invalid signing key file"))
    }

    /// Wiersz podpisu bajtów `data`.
    pub fn sign(&self, data: &[u8]) -> String {
        let sig = self.0.sign(data);
        format!("{SIG_TAG} {} {}\n", self.public().id, B64.encode(sig.to_bytes()))
    }
}

fn key_id(bytes: &[u8; 32]) -> String {
    Sha256::digest(bytes).iter().take(8).map(|b| format!("{b:02x}")).collect()
}

fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.trim_start_matches('\u{feff}').lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'))
}

fn decode_fixed<const N: usize>(s: &str) -> Option<[u8; N]> {
    B64.decode(s).ok()?.try_into().ok()
}

/// Klucze publiczne z pliku (puste wiersze i komentarze pomijane; błędny wiersz – błąd).
pub fn parse_public_keys(text: &str) -> Result<Vec<PublicKey>, String> {
    let mut out: Vec<PublicKey> = Vec::new();
    for line in lines(text) {
        let mut it = line.split_whitespace();
        let bad = || i18n::tr!("Invalid public key line: {line}", line = line.chars().take(80).collect::<String>());
        if it.next() != Some(PUBLIC_TAG) {
            return Err(bad());
        }
        let bytes = it.next().and_then(decode_fixed::<32>).ok_or_else(bad)?;
        let key = PublicKey::from_bytes(&bytes).map_err(|_| bad())?;
        if !out.contains(&key) {
            out.push(key);
        }
    }
    Ok(out)
}

/// Sprawdza podpis `sig_text` bajtów `data`; zwraca identyfikator klucza, którym podpisano.
/// Wystarczy jeden poprawny wiersz podpisu kluczem z `keys`.
pub fn verify(keys: &[PublicKey], data: &[u8], sig_text: &str) -> Result<String, String> {
    if keys.is_empty() {
        return Err(i18n::tr!("No public key to verify the signature"));
    }
    let mut known = false;
    for line in lines(sig_text) {
        let mut it = line.split_whitespace();
        if it.next() != Some(SIG_TAG) {
            continue;
        }
        let (Some(id), Some(raw)) = (it.next(), it.next()) else { continue };
        let Some(key) = keys.iter().find(|k| k.id == id) else { continue };
        known = true;
        let Some(bytes) = decode_fixed::<64>(raw) else { continue };
        if key.key.verify_strict(data, &Signature::from_bytes(&bytes)).is_ok() {
            return Ok(key.id.clone());
        }
    }
    Err(if known {
        i18n::tr!("The signature of the preset update index is invalid")
    } else {
        i18n::tr!("The preset update index is not signed with a trusted key")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(n: u8) -> SecretKey {
        SecretKey::from_seed(&[n; 32])
    }

    #[test]
    fn sign_and_verify() {
        let k = key(1);
        let pubs = parse_public_keys(&format!("# keys\n\n{}\n", k.public().to_line("release key"))).unwrap();
        assert_eq!(pubs.len(), 1);
        assert_eq!(pubs[0].id.len(), 16);
        let sig = k.sign(b"index bytes");
        assert_eq!(verify(&pubs, b"index bytes", &sig).unwrap(), pubs[0].id);
        // Zmienione dane albo podpis – błąd.
        assert!(verify(&pubs, b"index bytez", &sig).is_err());
        let mut bad = sig.clone().into_bytes();
        let i = bad.len() - 6;
        bad[i] = if bad[i] == b'A' { b'B' } else { b'A' };
        assert!(verify(&pubs, b"index bytes", &String::from_utf8(bad).unwrap()).is_err());
        // Brak kluczy, obcy klucz.
        assert!(verify(&[], b"index bytes", &sig).is_err());
        let other = parse_public_keys(&key(2).public().to_line("")).unwrap();
        let err = verify(&other, b"index bytes", &sig).unwrap_err();
        assert!(err.contains("trusted"), "{err}");
        assert!(verify(&pubs, b"index bytes", "garbage").is_err());
    }

    #[test]
    fn key_rotation_and_files() {
        let (a, b) = (key(3), key(4));
        let pubs =
            parse_public_keys(&format!("{}\n{}\n", a.public().to_line("old"), b.public().to_line("new"))).unwrap();
        // Podpis nowym kluczem, przed nim wiersz nieznanego klucza.
        let sig = format!("{}{}", key(9).sign(b"x"), b.sign(b"x"));
        assert_eq!(verify(&pubs, b"x", &sig).unwrap(), b.public().id);
        let parsed = SecretKey::parse(&a.to_file()).unwrap();
        assert_eq!(parsed.public(), a.public());
        assert!(SecretKey::parse("nothing").is_err());
        assert!(parse_public_keys("plyline-ed25519-pub notbase64").is_err());
        assert!(parse_public_keys("ssh-ed25519 AAAA").is_err());
        assert!(parse_public_keys("# only comments\n").unwrap().is_empty());
    }
}
