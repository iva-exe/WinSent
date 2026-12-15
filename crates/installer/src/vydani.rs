//! Seznam souborů vydání (`release/manifest.txt`).
//!
//! Píše ho `tools/publish.ps1`:
//!
//! ```text
//! verze 0.1.0+20261215.2326
//! <sha256> <velikost> syswatch.exe
//! ```
//!
//! Otisky chytí nedotažený nebo cestou změněný soubor a poškozenou
//! instalaci na disku. Nejsou to podpisy: kdo by ovládl repozitář,
//! přepíše i seznam.
//!
//! Instalátor bere, co je v seznamu, ne pevnou dvojici souborů. Při
//! aktualizaci totiž běží ten nainstalovaný, tedy o vydání starší,
//! a o souborech přidaných později by jinak nevěděl.

use std::path::Path;

/// Bez těchhle souborů to není Winsent.
pub const POVINNE: [&str; 3] = ["syswatch.exe", "syswatch-ui.exe", "WinsentSetup.exe"];

/// Nejvíc, kolik smí jeden soubor mít. Nesmysl v seznamu nemá
/// instalátor nechat stahovat do paměti bez konce.
const STROP: u64 = 200 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct Soubor {
    pub jmeno: String,
    pub velikost: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Vydani {
    pub verze: String,
    pub soubory: Vec<Soubor>,
}

impl Soubor {
    pub fn sedi(&self, data: &[u8]) -> bool {
        data.len() as u64 == self.velikost && sha256_hex(data).is_some_and(|h| h == self.sha256)
    }

    /// Leží v `dir` přesně tenhle soubor?
    pub fn sedi_na_disku(&self, dir: &Path) -> bool {
        let p = dir.join(&self.jmeno);
        // Velikost napřed: většinu rozdílů pozná bez čtení souboru.
        std::fs::metadata(&p).is_ok_and(|m| m.is_file() && m.len() == self.velikost)
            && std::fs::read(&p).is_ok_and(|d| self.sedi(&d))
    }
}

/// Jméno jde rovnou do cesty v Program Files, takže nic než prosté
/// jméno souboru neprojde.
fn jmeno_v_poradku(j: &str) -> bool {
    !j.is_empty()
        && j.len() <= 64
        && !j.starts_with(['.', '-'])
        && !j.ends_with('.')
        && j.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        // Přípony, které si instalátor dělá sám (viz `zapis`).
        && !["new", "old"].iter().any(|p| {
            j.rsplit_once('.')
                .is_some_and(|(_, k)| k.eq_ignore_ascii_case(p))
        })
}

pub fn precti(text: &str) -> Result<Vydani, String> {
    let mut radky = text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|r| !r.is_empty());
    let verze = radky
        .next()
        .and_then(|r| r.strip_prefix("verze "))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty() && v.len() <= 64)
        .ok_or("seznam souborů vydání nemá verzi")?;
    let mut soubory: Vec<Soubor> = Vec::new();
    for r in radky {
        let mut c = r.split_whitespace();
        let (Some(h), Some(v), Some(j), None) = (c.next(), c.next(), c.next(), c.next()) else {
            return Err("seznam souborů vydání je poškozený".into());
        };
        let velikost = v.parse::<u64>().ok().filter(|v| (1..=STROP).contains(v));
        let otisk = h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit());
        let znova = soubory.iter().any(|s| s.jmeno.eq_ignore_ascii_case(j));
        let (Some(velikost), true, true, false) = (velikost, otisk, jmeno_v_poradku(j), znova)
        else {
            return Err("seznam souborů vydání je poškozený".into());
        };
        soubory.push(Soubor {
            jmeno: j.into(),
            velikost,
            sha256: h.to_ascii_lowercase(),
        });
    }
    if let Some(chybi) = POVINNE
        .iter()
        .find(|p| !soubory.iter().any(|s| s.jmeno == **p))
    {
        return Err(format!("ve vydání chybí {chybi}"));
    }
    Ok(Vydani { verze, soubory })
}

/// SHA-256 přes CNG (součást Windows). `None` jen když CNG selže.
pub fn sha256_hex(data: &[u8]) -> Option<String> {
    use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
    let mut out = [0u8; 32];
    // SAFETY: pseudo-handle algoritmu je statický; buffery mají správné délky.
    let st = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) };
    st.is_ok()
        .then(|| out.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"; // "abc"

    fn seznam(navic: &str) -> String {
        format!("verze 1.0+1\r\n{H} 3 syswatch.exe\r\n{H} 3 syswatch-ui.exe\r\n{H} 3 WinsentSetup.exe\r\n{navic}")
    }

    #[test]
    fn precte_seznam() {
        let v = precti(&format!(
            "\u{feff}{}",
            seznam(&format!("{} 7 data.bin", H.to_uppercase()))
        ))
        .unwrap();
        assert_eq!((v.verze.as_str(), v.soubory.len()), ("1.0+1", 4));
        assert_eq!(
            (v.soubory[3].sha256.as_str(), v.soubory[3].velikost),
            (H, 7)
        );
        assert!(v.soubory[0].sedi(b"abc"));
        assert!(!v.soubory[0].sedi(b"abd") && !v.soubory[0].sedi(b"abcd"));
    }

    #[test]
    fn odmitne_podvrzene_jmeno_i_nesmysly() {
        for j in [
            r"..\x.exe",
            "../x.exe",
            r"C:\x.exe",
            "x.exe:ads",
            "..",
            ".x",
            "-x",
            "x.",
            "a/b",
            "syswatch.exe.old",
            "x.NEW",
            "SYSWATCH.EXE",
            "ž.exe",
        ] {
            assert!(precti(&seznam(&format!("{H} 3 {j}"))).is_err(), "{j}");
        }
        for r in [
            format!("{H} 0 x.exe"),
            format!("{H} -1 x.exe"),
            format!("{H} 999999999999 x.exe"),
            format!("{} 3 x.exe", &H[1..]),
            format!("{H} 3"),
            format!("{H} 3 x.exe navic"),
        ] {
            assert!(precti(&seznam(&r)).is_err(), "{r}");
        }
        assert!(precti("").is_err());
        assert!(precti("<html>404</html>").is_err());
        assert!(precti(&format!("verze 1\n{H} 3 syswatch.exe")).is_err());
    }

    /// Co leží v `release/`, musí projít tímtéž ověřením jako u lidí:
    /// seznam píše PowerShell, čte ho tenhle soubor.
    #[test]
    fn vydani_v_repozitari_sedi() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release");
        // Čerstvý klon nebo stav před prvním vydáním se seznamem.
        let Ok(text) = std::fs::read_to_string(dir.join("manifest.txt")) else {
            return;
        };
        let v = precti(&text).unwrap();
        let verze = std::fs::read_to_string(dir.join("version.txt")).unwrap();
        assert_eq!(v.verze, verze.trim().trim_start_matches('\u{feff}'));
        for s in &v.soubory {
            assert!(s.sedi_na_disku(&dir), "{} nesedí", s.jmeno);
        }
    }
}
