//! Zápis nové verze do složky instalace: buď celá, nebo vůbec.
//!
//! Nové soubory se napřed připraví vedle jako `*.new` a ověří. Teprve
//! pak se staré přejmenují na `*.old` a nové na jejich místo. Když se to
//! kdekoli zadrhne, vrátí se staré zpátky, takže nikdy nezůstane půlka
//! nové a půlka staré verze.
//!
//! Přejmenovat jde i běžící `.exe`. Instalátor díky tomu vymění i sám
//! sebe, protože aktualizace z aplikace běží právě z téhle složky.

use crate::vydani::Soubor;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn vedle(dir: &Path, jmeno: &str, pripona: &str) -> PathBuf {
    dir.join(format!("{jmeno}.{pripona}"))
}

/// Proces po ohlášeném konci ještě chvíli drží svůj soubor a antivirus
/// čerstvě zapsaný prohlíží. Pár vteřin trpělivosti je levnějších než
/// přerušená instalace.
fn zkousej<T>(pokusu: u32, mut f: impl FnMut() -> std::io::Result<T>) -> Result<T, String> {
    let mut posledni = String::new();
    for i in 0..pokusu {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(250));
        }
        match f() {
            Ok(v) => return Ok(v),
            Err(e) => posledni = e.to_string(),
        }
    }
    Err(posledni)
}

/// Smaže `*.new` a `*.old` z minula. Co zrovna běží, smazat nejde
/// a zůstane na příště.
pub fn uklid(dir: &Path, jmena: &[&str]) {
    for j in jmena {
        for p in ["new", "old"] {
            let _ = std::fs::remove_file(vedle(dir, j, p));
        }
    }
}

/// Vymění `soubory` v `dir`. Při chybě je ve složce to, co předtím.
pub fn vymen(dir: &Path, soubory: &[(&Soubor, Vec<u8>)], pokusu: u32) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("nelze vytvořit {}: {e}", dir.display()))?;
    let jmena: Vec<&str> = soubory.iter().map(|(s, _)| s.jmeno.as_str()).collect();
    uklid(dir, &jmena);

    for (s, data) in soubory {
        let novy = vedle(dir, &s.jmeno, "new");
        let r = zkousej(pokusu, || std::fs::write(&novy, data)).and_then(|()| {
            // Co se zapsalo, se ještě přečte: antivirus umí čerstvý
            // soubor odnést dřív, než dojde na výměnu.
            let zpet = zkousej(pokusu, || std::fs::read(&novy))?;
            if s.sedi(&zpet) {
                Ok(())
            } else {
                Err("zapsaný soubor nesouhlasí se staženým".into())
            }
        });
        if let Err(e) = r {
            uklid(dir, &jmena);
            return Err(format!("{} se nepodařilo zapsat: {e}", s.jmeno));
        }
    }

    // Co už je vyměněné: (jméno, byl tu předtím starý soubor).
    let mut hotovo: Vec<(&str, bool)> = Vec::new();
    for j in &jmena {
        let cil = dir.join(j);
        let stary = vedle(dir, j, "old");
        let byl = cil.exists();
        let r = if byl {
            // `.old` po minulé aktualizaci může ještě běžet a smazat
            // ani přepsat nejde. Uhne se mu stranou.
            if stary.exists() {
                let _ = std::fs::rename(&stary, volne_jmeno(dir, j));
            }
            zkousej(pokusu, || std::fs::rename(&cil, &stary))
        } else {
            Ok(())
        };
        let r = r.and_then(|()| {
            hotovo.push((j, byl));
            zkousej(pokusu, || std::fs::rename(vedle(dir, j, "new"), &cil))
        });
        if let Err(e) = r {
            for (j, byl) in hotovo.iter().rev() {
                let cil = dir.join(j);
                // Nový soubor zpátky na `.new`, uklidí se níž.
                let _ = std::fs::rename(&cil, vedle(dir, j, "new"));
                if *byl {
                    let _ = zkousej(pokusu, || std::fs::rename(vedle(dir, j, "old"), &cil));
                }
            }
            for j in &jmena {
                let _ = std::fs::remove_file(vedle(dir, j, "new"));
            }
            return Err(format!("{j} se nepodařilo vyměnit: {e}"));
        }
    }
    uklid(dir, &jmena);
    Ok(())
}

/// Kam odložit `.old`, který ještě drží běžící proces.
fn volne_jmeno(dir: &Path, jmeno: &str) -> PathBuf {
    (1..)
        .map(|i| vedle(dir, jmeno, &format!("{i}.old")))
        .find(|p| !p.exists())
        .expect("nekonečná řada")
}

/// Smaže všechny odložené `*.old`, které už nikdo nedrží.
pub fn uklid_odlozene(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().ends_with(".old") {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Smaže z profilu značky, které nesmí přežít do nové instalace: první
/// spuštění a zapnuté čtení pro Clauda (`mcp-*`, viz mcp/prepinac.rs
/// v UI) — jinak by po instalaci rovnou běželo, případně bez ochrany,
/// a nikdo by to nepotvrdil. Data uživatele zůstávají.
pub fn uklid_profil(dir: &Path) {
    for znacka in ["autostart-init", "mcp-zapnuto", "mcp-bez-ochrany"] {
        let _ = std::fs::remove_file(dir.join(znacka));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vydani::sha256_hex;

    fn s(jmeno: &str, data: &[u8]) -> Soubor {
        Soubor {
            jmeno: jmeno.into(),
            velikost: data.len() as u64,
            sha256: sha256_hex(data).unwrap(),
        }
    }
    fn slozka(jmeno: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("winsent-zapis-{jmeno}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn obsah(d: &Path) -> Vec<(String, String)> {
        let mut v: Vec<_> = std::fs::read_dir(d)
            .unwrap()
            .flatten()
            .map(|e| {
                let t = String::from_utf8_lossy(&std::fs::read(e.path()).unwrap()).into_owned();
                (e.file_name().to_string_lossy().into_owned(), t)
            })
            .collect();
        v.sort();
        v
    }
    fn dvojice(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn vymeni_vsechno_a_uklidi_po_sobe() {
        let d = slozka("ok");
        std::fs::write(d.join("a.exe"), "stare").unwrap();
        std::fs::write(d.join("a.exe.old"), "jeste starsi").unwrap();
        let (a, b) = (s("a.exe", b"nove"), s("b.exe", b"druhy"));
        vymen(&d, &[(&a, b"nove".to_vec()), (&b, b"druhy".to_vec())], 2).unwrap();
        assert_eq!(obsah(&d), dvojice(&[("a.exe", "nove"), ("b.exe", "druhy")]));
        assert!(a.sedi_na_disku(&d) && b.sedi_na_disku(&d));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn pri_chybe_vrati_puvodni_stav() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = slozka("zpet");
        std::fs::write(d.join("a.exe"), "stare a").unwrap();
        std::fs::write(d.join("c.exe"), "stare c").unwrap();
        // `c.exe` někdo drží bez sdílení mazání: přejmenovat nejde.
        let drzi = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(d.join("c.exe"))
            .unwrap();
        let (a, b, c) = (s("a.exe", b"1"), s("b.exe", b"2"), s("c.exe", b"3"));
        let e = vymen(
            &d,
            &[
                (&a, b"1".to_vec()),
                (&b, b"2".to_vec()),
                (&c, b"3".to_vec()),
            ],
            2,
        )
        .unwrap_err();
        assert!(e.contains("c.exe"), "{e}");
        drop(drzi);
        assert_eq!(
            obsah(&d),
            dvojice(&[("a.exe", "stare a"), ("c.exe", "stare c")])
        );
        // Data, která nesedí s otiskem, se na místo nedostanou.
        assert!(vymen(&d, &[(&a, b"jine".to_vec())], 2).is_err());
        assert_eq!(
            obsah(&d),
            dvojice(&[("a.exe", "stare a"), ("c.exe", "stare c")])
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Nejdůležitější případ: instalátor mění sám sebe za běhu, a to
    /// i podruhé, dokud ten minulý ještě neskončil.
    #[test]
    fn vymeni_i_bezici_program() {
        let d = slozka("bezi");
        let sys = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
        let exe = std::fs::read(sys.join("PING.EXE")).unwrap();
        let pust = || {
            std::process::Command::new(d.join("a.exe"))
                .args(["-n", "30", "127.0.0.1"])
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap()
        };
        std::fs::write(d.join("a.exe"), &exe).unwrap();
        let mut prvni = pust();
        let stejny = s("a.exe", &exe);
        vymen(&d, &[(&stejny, exe.clone())], 2).unwrap();
        let mut druhy = pust();
        let novy = s("a.exe", b"nove");
        let r = vymen(&d, &[(&novy, b"nove".to_vec())], 2);
        for p in [&mut prvni, &mut druhy] {
            p.kill().unwrap();
            p.wait().unwrap();
        }
        r.unwrap();
        assert!(novy.sedi_na_disku(&d));
        let mut zbyva = 20;
        while obsah(&d).len() > 1 && zbyva > 0 {
            uklid_odlozene(&d);
            std::thread::sleep(Duration::from_millis(100));
            zbyva -= 1;
        }
        assert_eq!(obsah(&d), dvojice(&[("a.exe", "nove")]));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn uklid_profilu_maze_jen_znacky() {
        let dir = std::env::temp_dir().join("winsent-test-uklid-profilu");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["autostart-init", "mcp-zapnuto", "mcp-bez-ochrany", "ui.json", "devtools-historie"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        uklid_profil(&dir);
        let mut zbylo: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        zbylo.sort();
        assert_eq!(zbylo, ["devtools-historie", "ui.json"]);
        // Podruhé a bez složky: nic, co by spadlo.
        uklid_profil(&dir.join("neni"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
