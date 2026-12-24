//! Cizí profily ve výsledcích služby.
//!
//! Služba (SYSTEM) vidí celý disk, takže hledání i rozbory by běžnému
//! účtu prozradily jména souborů v profilech ostatních. Co leží pod
//! `X:\Users\<jméno>`, se proto vrátí jen tomu, koho by Windows do té
//! složky pustily. Ptá se jednou na profil a dotaz.

use std::collections::HashMap;
use std::path::Path;

use core_types::proc::CleanupReport;

/// Odpovědi pro jeden dotaz klienta.
pub struct Profily<'a> {
    smi: Box<dyn Fn(&Path) -> bool + 'a>,
    znam: HashMap<String, bool>,
}

impl<'a> Profily<'a> {
    /// `smi` = pustily by Windows klienta do téhle složky?
    pub fn new(smi: impl Fn(&Path) -> bool + 'a) -> Profily<'a> {
        Profily {
            smi: Box::new(smi),
            znam: HashMap::new(),
        }
    }

    /// Smí klient vidět tuhle cestu?
    pub fn smi(&mut self, cesta: &str) -> bool {
        let Some(p) = profil(cesta) else {
            return true;
        };
        let klic = p.to_lowercase();
        if let Some(&v) = self.znam.get(&klic) {
            return v;
        }
        let v = (self.smi)(Path::new(p));
        self.znam.insert(klic, v);
        v
    }

    /// Rozbor disků bez nepřístupných cest.
    pub fn rozbor(&mut self, mut r: CleanupReport) -> CleanupReport {
        r.dups = self.skupiny(r.dups);
        r.zero_byte.retain(|p| self.smi(p));
        r.junk.retain(|(p, _)| self.smi(p));
        r.big_files.retain(|(_, p, _)| self.smi(p));
        r.big_dirs.retain(|(_, p, _)| self.smi(p));
        r
    }

    /// Skupiny duplicit; když z ní zbyde jediný soubor, není s čím.
    pub fn skupiny(&mut self, s: Vec<(u64, Vec<String>)>) -> Vec<(u64, Vec<String>)> {
        s.into_iter()
            .filter_map(|(v, mut cesty)| {
                cesty.retain(|p| self.smi(p));
                (cesty.len() > 1).then_some((v, cesty))
            })
            .collect()
    }

    /// Text s výpisy pádů: sekce o souborech z cizích profilů pryč.
    pub fn vypisy(&mut self, text: &str) -> String {
        let predel = format!("\n{}\n", "=".repeat(60));
        let mut casti = text.split(predel.as_str());
        let mut out = casti.next().unwrap_or_default().to_string();
        let mut nechat = true;
        for c in casti {
            // Část bez hlavičky patří k té předchozí: předěl si do svého
            // hlášení mohl napsat kdokoli.
            if let Some(cesta) = c.strip_prefix("Soubor:").or(c.strip_prefix("Výpis ")) {
                nechat = self.smi(cesta.trim_start());
            }
            if nechat {
                out.push_str(&predel);
                out.push_str(c);
            }
        }
        if out.is_empty() && !text.is_empty() {
            out.push_str("K tomuhle incidentu se žádný výpis paměti ani hlášení nenašly.\n");
        }
        out
    }
}

/// `X:\Users\<jméno>` z cesty, která na něj ukazuje nebo leží pod ním.
fn profil(cesta: &str) -> Option<&str> {
    let oddelovac = |c: char| c == '\\' || c == '/';
    let c = cesta.strip_prefix(r"\\?\").unwrap_or(cesta);
    let b = c.as_bytes();
    if b.len() < 4 || !b[0].is_ascii_alphabetic() || b[1] != b':' || !oddelovac(b[2] as char) {
        return None;
    }
    let (users, jmeno) = c[3..].split_once(oddelovac)?;
    if !users.eq_ignore_ascii_case("users") {
        return None;
    }
    let delka = jmeno.find(oddelovac).unwrap_or(jmeno.len());
    (delka > 0).then(|| &c[..3 + users.len() + 1 + delka])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn jen_eva(p: &Path) -> bool {
        p.to_string_lossy().to_lowercase().ends_with(r"\eva")
    }

    #[test]
    fn profil_z_cesty() {
        assert_eq!(profil(r"C:\Users\Eva\a\b.txt"), Some(r"C:\Users\Eva"));
        assert_eq!(profil(r"d:\USERS\Eva"), Some(r"d:\USERS\Eva"));
        assert_eq!(profil("C:/Users/Eva/x"), Some("C:/Users/Eva"));
        assert_eq!(profil(r"\\?\C:\Users\Eva\x"), Some(r"C:\Users\Eva"));
        assert_eq!(profil(r"C:\Users"), None);
        assert_eq!(profil(r"C:\Users\"), None);
        assert_eq!(profil(r"C:\UsersX\Eva\a"), None);
        assert_eq!(profil(r"D:\Data\Users\Eva"), None);
        assert_eq!(profil("é"), None);
    }

    // Tisíce nálezů, ale jediný dotaz na práva profilu.
    #[test]
    fn pta_se_jednou_na_profil() {
        let dotazu = Cell::new(0);
        let mut p = Profily::new(|c| {
            dotazu.set(dotazu.get() + 1);
            jen_eva(c)
        });
        for i in 0..1000 {
            assert!(p.smi(&format!(r"C:\Users\Eva\{i}")));
            assert!(!p.smi(&format!(r"C:\USERS\Adam\{i}")));
            assert!(p.smi(&format!(r"C:\Hry\{i}")));
        }
        drop(p);
        assert_eq!(dotazu.get(), 2);
    }

    #[test]
    fn rozbor_a_vypisy_bez_cizich() {
        let mut p = Profily::new(jen_eva);
        let (moje, cizi) = (r"C:\Users\Eva\a".to_string(), r"C:\Users\Adam\a".to_string());
        let r = p.rozbor(CleanupReport {
            dups: vec![
                (1, vec![moje.clone(), cizi.clone()]),
                (2, vec![moje.clone(), cizi.clone(), r"D:\a".into()]),
            ],
            zero_byte: vec![cizi.clone()],
            junk: vec![(cizi.clone(), 1), (r"C:\Windows\Temp".into(), 2)],
            finished_ts: 5,
            big_files: vec![('C', cizi.clone(), 9), ('C', moje.clone(), 8)],
            big_dirs: vec![('C', cizi, 9)],
        });
        assert_eq!(r.dups, vec![(2, vec![moje.clone(), r"D:\a".into()])]);
        assert!(r.zero_byte.is_empty() && r.big_dirs.is_empty());
        assert_eq!(r.junk.len(), 1);
        assert_eq!(r.big_files, vec![('C', moje, 8)]);

        let sekce = |s: &str| format!("\n{}\n{s}\n", "=".repeat(60));
        let podvrh = sekce("bez hlavičky");
        let text = [
            sekce("Soubor:   C:\\Users\\Adam\\AppData\\x.dmp\nVelikost: 5 B\n"),
            podvrh,
            sekce("Výpis C:\\Users\\Adam\\y.dmp nejde otevřít: chyba"),
            sekce("Soubor:   C:\\Users\\Eva\\z.dmp\nVelikost: 5 B\n"),
        ]
        .concat();
        let v = p.vypisy(&text);
        assert!(!v.contains("Adam") && !v.contains("bez hlavičky"), "{v}");
        assert!(v.contains("z.dmp"));
        assert_eq!(p.vypisy("nic\n"), "nic\n");
    }
}
