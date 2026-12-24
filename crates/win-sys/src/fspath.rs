//! Kanonický tvar cesty a odkazy v ní (v11) — pro validační vrstvu.
//!
//! Kontrola „smí se tohle smazat?" porovnává řetězce. To má smysl jen
//! nad cestou, která je JEDNOZNAČNÁ: `C:\PROGRA~1` je tatáž složka jako
//! `C:\Program Files`, `…\Temp\..\..\Windows` vede do Windows a junction
//! v Tempu může ukazovat kamkoli. Tady se cesta převede na plný dlouhý
//! tvar a zjistí se, jestli se po cestě někde neodbočuje.
//!
//! Jen čte metadata — nic neotevírá pro čtení obsahu (u souborů
//! OneDrive by to stáhlo data z cloudu).

use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{
    FindClose, FindFirstFileW, GetDriveTypeW, GetFileAttributesW, GetFullPathNameW,
    GetLongPathNameW, GetShortPathNameW, FILE_ATTRIBUTE_REPARSE_POINT, INVALID_FILE_ATTRIBUTES,
    WIN32_FIND_DATAW,
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Volání ve tvaru „zeptej se na délku, alokuj, zavolej znovu".
fn two_phase(f: impl Fn(Option<&mut [u16]>) -> u32) -> Option<String> {
    let need = f(None);
    if need == 0 {
        return None;
    }
    let mut buf = vec![0u16; need as usize + 1];
    let len = f(Some(&mut buf));
    if len == 0 || len as usize >= buf.len() {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..len as usize]))
}

/// Plná cesta (`GetFullPathNameW`) rozvinutá na dlouhá jména
/// (`GetLongPathNameW` — `PROGRA~1` → `Program Files`). Cesta musí
/// existovat, jinak dlouhá jména zjistit nejde → `None`.
pub fn full_long_path(path: &str) -> Option<String> {
    if path.contains('\0') {
        return None;
    }
    let w = wide(path);
    // SAFETY: vstup je NUL-ukončený, výstupní buffer má délku, kterou
    // si API samo řeklo.
    let full = two_phase(|buf| unsafe { GetFullPathNameW(PCWSTR(w.as_ptr()), buf, None) })?;
    let wf = wide(&full);
    // SAFETY: totéž.
    two_phase(|buf| unsafe { GetLongPathNameW(PCWSTR(wf.as_ptr()), buf) })
}

/// Krátký (8.3) tvar existující cesty. Pro testy obcházení kontrol
/// — v produkci se nevolá.
pub fn short_path(path: &str) -> Option<String> {
    let w = wide(path);
    // SAFETY: vstup je NUL-ukončený, buffer má délku od API.
    two_phase(|buf| unsafe { GetShortPathNameW(PCWSTR(w.as_ptr()), buf) })
}

/// Kořen disku nebo složka, kterou sdílí víc programů (Windows, System32,
/// Program Files, profil, Dokumenty…)? Nikdy to není složka JEDNOHO
/// programu, i když to o sobě v registru tvrdí: Blender má
/// `InstallLocation` „D:\". Takový
/// řádek by ukázal velikost celého disku a po odinstalaci by disk
/// vypsal mezi zbytky po programu.
///
/// Nejednoznačná cesta (relativní, `/c:`, `..`) je taky `true` — když
/// nevíme, kam vede, nepatří nikomu. Na disk se nesahá.
pub fn spolecna_slozka(path: &str) -> bool {
    let p = path.trim().trim_matches('"').replace('/', "\\");
    let p = p.strip_prefix(r"\\?\").unwrap_or(&p).to_lowercase();
    if let Some(sit) = p.strip_prefix(r"\\") {
        // `\\server\sdílená` je kořen; níž už může být program.
        return sit.split('\\').filter(|c| !c.is_empty()).count() <= 2;
    }
    let b = p.as_bytes();
    if b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' || b[2] != b'\\' {
        return true;
    }
    let casti: Vec<&str> = p[3..].split('\\').filter(|c| !c.is_empty()).collect();
    if casti
        .iter()
        .any(|c| c.trim_end_matches(['.', ' ']).is_empty())
    {
        return true;
    }
    matches!(
        casti.as_slice(),
        [] | ["windows" | "program files" | "program files (x86)" | "programdata" | "users"]
            | [
                "windows",
                "system32" | "syswow64" | "sysnative" | "fonts" | "winsxs" | "assembly" | "inf"
                    | "help" | "shellnew" | "installer" | "temp"
            ]
            | ["windows", "winsxs", "manifests"]
            | ["windows", "system32" | "syswow64", "drivers"]
            | [
                "program files" | "program files (x86)",
                "common files" | "windowsapps"
            ]
            | ["users", _]
            | [
                "users",
                _,
                "appdata" | "desktop" | "documents" | "downloads" | "pictures" | "music"
                    | "videos" | "onedrive"
            ]
            | ["users", _, "appdata", "local" | "locallow" | "roaming"]
            | ["users", _, "appdata", "local", "programs" | "temp"]
            | [.., "start menu"]
            | [.., "start menu", "programs"]
            | [.., "start menu", "programs", "startup"]
    )
}

/// Vede cesta jen po místních discích tohohle počítače?
///
/// Cesty z registru si píše každý účet sám (instalace „jen pro mě“) a čte
/// je služba pod SYSTEM. Už pouhý dotaz na existenci síťové cesty ji
/// přiměje přihlásit se účtem počítače k cizímu serveru. Proto se tohle
/// volá PŘED prvním dotykem disku. Odkazy se rozbalí a jejich cíl
/// projde stejnou kontrolou; ptá se shora, ať se přes odkaz nesahá dřív,
/// než je ověřený. Neexistující místní cesta je pořád místní.
pub fn je_mistni_cesta(path: &str) -> bool {
    mistni(path, 0)
}

fn mistni(path: &str, zanoreni: u32) -> bool {
    let p = path.trim().trim_matches('"').replace('/', "\\");
    let p = p
        .strip_prefix(r"\\?\")
        .or_else(|| p.strip_prefix(r"\??\"))
        .unwrap_or(&p);
    let b = p.as_bytes();
    if zanoreni > 8 || b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' || b[2] != b'\\' {
        return false;
    }
    let koren = wide(&p[..3]);
    // SAFETY: NUL-ukončený vstup.
    // 2 = vyměnitelný, 3 = pevný; síťový (4) ani neznámý ne. 1 = takový
    // disk teď není: nevede nikam a volající zjistí, že cesta neexistuje.
    match unsafe { GetDriveTypeW(PCWSTR(koren.as_ptr())) } {
        2 | 3 => {}
        1 => return true,
        _ => return false,
    }
    let mut cur = p[..2].to_string();
    let casti: Vec<&str> = p[3..].split('\\').filter(|c| !c.is_empty()).collect();
    // `..` by po rozbalení odkazu vedlo jinam, než kam řetězec ukazuje.
    if casti.contains(&"..") {
        return false;
    }
    for (i, c) in casti.iter().enumerate() {
        let rodic = cur.clone();
        cur.push('\\');
        cur.push_str(c);
        match reparse(&cur) {
            Odkaz::Zadny => continue,
            // Dál už nic není (nebo to nejde přečíst) — disk je místní.
            Odkaz::Necitelne => return true,
            // Bez bitu „name surrogate“ tag nikam neodkazuje.
            Odkaz::Tag(t) if t & 0x2000_0000 == 0 => continue,
            Odkaz::Tag(_) => {}
        }
        let Ok(cil) = std::fs::read_link(&cur) else {
            return false;
        };
        let cil = cil.to_string_lossy().into_owned();
        // Přípojný bod svazku míří na `\\?\Volume{…}` — vždy místní.
        if cil.to_ascii_lowercase().contains("volume{") && cil.starts_with(r"\\?\") {
            continue;
        }
        let mut cil = if cil.starts_with('\\') || cil.as_bytes().get(1) == Some(&b':') {
            cil
        } else {
            format!(r"{rodic}\{cil}")
        };
        for z in &casti[i + 1..] {
            cil.push('\\');
            cil.push_str(z);
        }
        return mistni(&cil, zanoreni + 1);
    }
    true
}

/// Smaže složku, ve které nejsou žádné soubory, i s prázdnými
/// podsložkami. Mazaná složka se drží otevřená a musí ležet přesně na
/// zadané cestě: kdo by mezi kontrolou a smazáním vyměnil některou část
/// cesty za odkaz, dostane chybu, ne smazání cizí složky pod SYSTEM.
/// Neprázdnou složku Windows odmítnou samy.
pub fn smaz_prazdnou_slozku(cesta: &str) -> std::io::Result<()> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        FileDispositionInfo, GetFinalPathNameByHandleW, SetFileInformationByHandle,
        FILE_DISPOSITION_INFO, GETFINALPATHNAMEBYHANDLE_FLAGS,
    };
    for e in std::fs::read_dir(cesta)? {
        let e = e?;
        // Odkaz (junction) není `is_dir` — nesleduje se a složka zůstane.
        if e.file_type()?.is_dir() {
            smaz_prazdnou_slozku(&e.path().to_string_lossy())?;
        }
    }
    // DELETE | FILE_READ_ATTRIBUTES; BACKUP_SEMANTICS | OPEN_REPARSE_POINT.
    let f = std::fs::OpenOptions::new()
        .access_mode(0x0001_0000 | 0x80)
        .custom_flags(0x0200_0000 | 0x0020_0000)
        .open(cesta)?;
    let atributy = f.metadata()?.file_attributes();
    let h = HANDLE(f.as_raw_handle());
    let mut buf = vec![0u16; 32_768];
    // SAFETY: handle patří otevřenému `f`, buffer je lokální.
    let n = unsafe { GetFinalPathNameByHandleW(h, &mut buf, GETFINALPATHNAMEBYHANDLE_FLAGS(0)) };
    let skutecna = String::from_utf16_lossy(&buf[..(n as usize).min(buf.len())]);
    let holy = |c: &str| c.trim_start_matches(r"\\?\").trim_end_matches('\\').to_lowercase();
    if n == 0
        || atributy & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        || holy(&skutecna) != holy(cesta)
    {
        return Err(std::io::Error::other("složka leží jinde, než vede cesta"));
    }
    let info = FILE_DISPOSITION_INFO { DeleteFile: true.into() };
    // SAFETY: totéž; velikost odpovídá struktuře.
    unsafe {
        SetFileInformationByHandle(
            h,
            FileDispositionInfo,
            (&info as *const FILE_DISPOSITION_INFO).cast(),
            std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    }
    .map_err(|e| std::io::Error::other(e.message()))
}

/// Co leží na jednom místě cesty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Odkaz {
    /// Obyčejný soubor nebo složka.
    Zadny,
    /// Reparse point s tímto tagem (junction, symlink, cloud soubor…).
    Tag(u32),
    /// Atributy nejdou přečíst.
    Necitelne,
}

/// Je na cestě (soubor či složka) reparse point, a jaký?
pub fn reparse(path: &str) -> Odkaz {
    let w = wide(path);
    // SAFETY: NUL-ukončený vstup.
    let attrs = unsafe { GetFileAttributesW(PCWSTR(w.as_ptr())) };
    if attrs == INVALID_FILE_ATTRIBUTES {
        return Odkaz::Necitelne;
    }
    if attrs & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 {
        return Odkaz::Zadny;
    }
    // Tag nese WIN32_FIND_DATAW.dwReserved0 — bez otevírání souboru.
    let mut fd = WIN32_FIND_DATAW::default();
    // SAFETY: handle se zavírá; `fd` je lokální.
    unsafe {
        match FindFirstFileW(PCWSTR(w.as_ptr()), &mut fd) {
            Ok(h) => {
                let _ = FindClose(h);
                Odkaz::Tag(fd.dwReserved0)
            }
            Err(_) => Odkaz::Necitelne,
        }
    }
}

/// Tagy, které cestu NEPŘESMĚROVÁVAJÍ jinam: soubory OneDrive a jiných
/// cloudových synchronizací (rodina `IO_REPARSE_TAG_CLOUD_*`), deduplikace
/// a komprimace Windows (WOF). Junction, symlink, přípojný bod svazku
/// i linuxové symlinky WSL mají bit „name surrogate" a sem nepatří.
pub fn tag_neodkazuje(tag: u32) -> bool {
    const DEDUP: u32 = 0x8000_0013;
    const WOF: u32 = 0x8000_0017;
    // IO_REPARSE_TAG_CLOUD až CLOUD_F: 0x9000_001A, 0x9000_101A … 0x9000_F01A.
    let cloud = tag & 0xFFFF_0FFF == 0x9000_001A;
    cloud || tag == DEDUP || tag == WOF
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spolecne_slozky_nejsou_slozka_programu() {
        for p in [
            "C:", r"C:\", "c:/", "/c:", r"\c:", r"\\?\C:\", r"C:\.", r"C:\Windows\..", "", ".",
            "\"D:\\\"", r"C:\Windows\", r"c:\windows\system32", r"C:\Program Files",
            r"C:\Program Files (x86)\Common Files", r"C:\ProgramData", r"C:\Users\Jana\",
            r"C:\Users\Jana\AppData\Local\Programs", r"C:\Users\Jana\Documents",
            r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\", r"\\server\data",
        ] {
            assert!(spolecna_slozka(p), "{p} je společná");
        }
        for p in [
            r"C:\Program Files\Autodesk\AutoCAD 2021", r"D:\hry", "C:/Riot Games/League of Legends",
            r"C:\Users\Jana\AppData\Local\Programs\App", r"C:\Autodesk\",
            r"C:\Windows\UpdateAssistant", r"\\server\data\App",
        ] {
            assert!(!spolecna_slozka(p), "{p} patří programu");
        }
    }

    // Odpojený disk není síť: program z něj jde uklidit z registru.
    #[test]
    fn chybejici_disk_je_mistni() {
        let volne = (b'D'..=b'Z').map(char::from).find(|l| {
            let k = wide(&format!(r"{l}:\"));
            // SAFETY: NUL-ukončený vstup.
            1 == unsafe { GetDriveTypeW(PCWSTR(k.as_ptr())) }
        });
        if let Some(l) = volne {
            assert!(je_mistni_cesta(&format!(r"{l}:\Hry\Neco")));
        }
    }

    #[test]
    fn maze_se_jen_prazdna_a_jen_na_sve_ceste() {
        let d = std::env::temp_dir().join(format!("winsent-prazdna-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(r"prava\obsah\a\b")).unwrap();
        let d = std::path::PathBuf::from(full_long_path(&d.to_string_lossy()).unwrap());
        let cesta = |c: &str| d.join(c).to_string_lossy().into_owned();
        let ok = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J", &cesta("odkaz"), &cesta("prava")])
            .output()
            .is_ok_and(|o| o.status.success());
        if ok {
            // Podstrčený odkaz v cestě i odkaz sám.
            assert!(smaz_prazdnou_slozku(&cesta(r"odkaz\obsah\a\b")).is_err());
            assert!(smaz_prazdnou_slozku(&cesta("odkaz")).is_err());
            assert!(d.join(r"prava\obsah\a\b").exists());
            let _ = std::fs::remove_dir(d.join("odkaz"));
        }
        std::fs::write(d.join(r"prava\soubor"), b"x").unwrap();
        assert!(smaz_prazdnou_slozku(&cesta("prava")).is_err());
        assert!(d.join(r"prava\soubor").exists());
        std::fs::create_dir_all(d.join(r"prazdna\x\y")).unwrap();
        smaz_prazdnou_slozku(&cesta("prazdna")).unwrap();
        assert!(!d.join("prazdna").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    // Na síťovou cestu se služba nesmí ani zeptat; test proto zkouší jen
    // tvary, které skončí před dotykem disku.
    #[test]
    fn mistni_cesta_nikdy_nevede_na_sit() {
        for p in [
            r"\\server\data\app.exe", "//server/data", r"\\?\UNC\server\data", r"\\.\C:\x",
            r"\??\UNC\server\data", r"\\?\GLOBALROOT\x", "app.exe", r"\app.exe", "C:app.exe", "",
            r"C:\a\..\b", "\"\\\\server\\data\"",
        ] {
            assert!(!je_mistni_cesta(p), "{p}");
        }
        let tmp = std::env::temp_dir();
        assert!(je_mistni_cesta(&tmp.to_string_lossy()));
        assert!(je_mistni_cesta(&tmp.join("urcite").join("neni.exe").to_string_lossy()));
    }

    // Junction na místní složku je pořád místní (hry přesunuté na jiný disk).
    #[test]
    fn mistni_cesta_pres_junction() {
        let z = std::env::temp_dir().join(format!("winsent-mistni-{}", std::process::id()));
        let cil = z.join("cil");
        std::fs::create_dir_all(cil.join("app")).expect("složka");
        let odkaz = z.join("odkaz");
        let ok = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&odkaz)
            .arg(&cil)
            .output()
            .is_ok_and(|o| o.status.success());
        if ok {
            assert!(je_mistni_cesta(&odkaz.join("app").to_string_lossy()));
        }
        let _ = std::fs::remove_dir(&odkaz);
        let _ = std::fs::remove_dir_all(&z);
    }

    #[test]
    fn plna_dlouha_cesta() {
        let tmp = std::env::temp_dir().join("winsent-fspath-test.tmp");
        std::fs::write(&tmp, b"x").expect("zapsat");
        let s = tmp.to_string_lossy().into_owned();
        let p = full_long_path(&s).expect("existující cesta");
        assert!(
            p.eq_ignore_ascii_case(&s)
                || p.to_ascii_lowercase().ends_with("winsent-fspath-test.tmp")
        );
        // Krátký tvar se rozvine zpátky.
        if let Some(short) = short_path(&s) {
            let back = full_long_path(&short).expect("zpět na dlouhý tvar");
            assert!(back.eq_ignore_ascii_case(&p), "{short} → {back} ≠ {p}");
        }
        assert_eq!(reparse(&s), Odkaz::Zadny);
        let _ = std::fs::remove_file(&tmp);
        assert!(full_long_path(&s).is_none(), "neexistující cesta");
        assert!(full_long_path("C:\\a\0b").is_none());
    }

    #[test]
    fn cloud_ano_junction_ne() {
        assert!(tag_neodkazuje(0x9000_001A));
        assert!(tag_neodkazuje(0x9000_601A));
        assert!(tag_neodkazuje(0x8000_0013));
        assert!(!tag_neodkazuje(0xA000_0003), "mount point / junction");
        assert!(!tag_neodkazuje(0xA000_000C), "symlink");
        assert!(!tag_neodkazuje(0xA000_001D), "WSL symlink");
        assert!(!tag_neodkazuje(0x8000_001B), "AppExecLink");
    }
}
