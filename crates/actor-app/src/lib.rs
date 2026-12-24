//! actor-app — odinstalace aplikace (v8, SPEC kap. 5.3).
//!
//! Nikdy nemažeme instalaci sami: spustí se **oficiální odinstalátor**
//! aplikace. Co po něm zbyde, se uživateli jen UKÁŽE (mapa souborů
//! proti disku) — smazání zbytků je samostatné rozhodnutí přes
//! actor-file (koš), ne automatický krok.
//!
//! ⚠ ODINSTALÁTOR SE NIKDY NESPOUŠTÍ Z TÉTO CRATE ANI ZE SLUŽBY.
//! Služba běží jako SYSTEM v session 0 (izolovaná neviditelná plocha).
//! Odinstalátor odtud by:
//!   • neměl kam vykreslit dialogy — uživatel je nemůže odkliknout,
//!   • běžel pod SYSTEM, takže `HKEY_CURRENT_USER` je hive SYSTEMu
//!     a instalace „jen pro mě" by se odinstalovala z cizího registru,
//!   • dostal práva, se kterými nepočítá — pozorovaný následek byl
//!     zásek systému a rozbité audio (Overwolf aplikace).
//! Spuštění proto dělá UI proces, který běží pod přihlášeným
//! uživatelem; služba akci jen validuje a auditje.

use core_types::action::{Action, PlanStep};
use validate::Uklid;

/// Fáze 1 — PLÁN: co se spustí a co bude následovat. Nic nemění.
/// `sid` = účet klienta; programy jiných účtů se nehledají.
pub fn plan(action: &Action, sid: Option<&str>) -> Vec<PlanStep> {
    let Action::UninstallApp { identity_key } = action else {
        return Vec::new();
    };
    let name = identity_key.strip_prefix("app:").unwrap_or(identity_key);
    let cmd = validate::uninstall_command(name, sid);
    let mut steps = vec![PlanStep {
        description: match &cmd {
            Some(c) => format!("spustit oficiální odinstalátor: {c}"),
            None => "odinstalátor se nepodařilo najít".into(),
        },
        // Odinstalace se nevrací — případné zbytky ano (koš).
        reversible: false,
    }];
    steps.push(PlanStep {
        description: "projít okno odinstalátoru (dialogy potvrzuješ ty)".into(),
        reversible: false,
    });
    steps.push(PlanStep {
        description: "po dokončení Winsent porovná mapu souborů s diskem a ukáže, co zbylo".into(),
        reversible: true,
    });
    steps
}

/// Fáze 4 — OVĚŘENÍ: aplikace už v registru není. Čte se ZNOVU;
/// nikdy se netvářit, že odinstalace proběhla.
pub fn verify(action: &Action, sid: Option<&str>) -> bool {
    let Action::UninstallApp { identity_key } = action else {
        return false;
    };
    let name = identity_key.strip_prefix("app:").unwrap_or(identity_key);
    validate::uninstall_command(name, sid).is_none()
}

/// Předává odinstalační příkaz práci jinému programu?
///
/// Steam má u her `UninstallString` ve tvaru
/// `steam.exe steam://uninstall/<appid>`: klient se vrátí okamžitě,
/// odinstalaci provede až po potvrzení ve svém okně. Návratový kód ani
/// registr hned po spuštění tedy nic neříkají — a Winsent to hlásil
/// jako `failed`. Naměřeno na exportu jednoho stroje: dvanáct „selhání"
/// téže odinstalace za jediný den, přitom se nikdy nic nepokazilo.
///
/// Poznává se podle protokolového odkazu v příkazu; stejně se chová
/// i launcher Epicu a Heroic.
pub fn hands_off(command: &str) -> Option<&'static str> {
    let lc = command.to_ascii_lowercase();
    for (needle, who) in [
        ("steam://uninstall", "Steamu"),
        ("com.epicgames.launcher://", "launcheru Epic Games"),
        ("heroic://", "launcheru Heroic"),
        ("goggalaxy://", "GOG Galaxy"),
        ("ubisoftconnect://", "Ubisoft Connectu"),
        ("eaclient://", "aplikaci EA"),
    ] {
        if lc.contains(needle) {
            return Some(who);
        }
    }
    None
}

/// Zbytky po odinstalaci: cesty z mapy souborů, které na disku pořád
/// jsou. Volá se PO odinstalaci — čistě čtecí, nic nemaže.
pub fn leftovers(paths: &[String]) -> Vec<String> {
    paths
        .iter()
        .filter(|p| {
            // Registry větve se takhle kontrolovat nedají.
            // Celý disk ani společná složka nejsou zbytek po programu.
            !p.starts_with("HK")
                && !win_sys::fspath::spolecna_slozka(p)
                && win_sys::fspath::je_mistni_cesta(p)
                && std::path::Path::new(p).exists()
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Plán vždy vysvětlí, že dialogy odklikává uživatel.
    #[test]
    fn plan_mentions_official_uninstaller() {
        let a = Action::UninstallApp {
            identity_key: "app:neexistujici aplikace xyz".into(),
        };
        let steps = plan(&a, None);
        assert_eq!(steps.len(), 3);
        assert!(steps[2].description.contains("zbylo"));
    }

    // Zbytky: existující cesty ano, registry větve a smazané ne.
    #[test]
    fn leftovers_filters_paths() {
        let tmp = std::env::temp_dir().join("winsent-actor-app-test.tmp");
        std::fs::write(&tmp, b"x").expect("zapsat");
        let paths = vec![
            tmp.to_string_lossy().into_owned(),
            r"C:\neexistuje-xyz\a.txt".into(),
            r"HKLM\SOFTWARE\Neco".into(),
            r"C:\".into(),
            "C:".into(),
            r"C:\Windows".into(),
        ];
        let left = leftovers(&paths);
        assert_eq!(left.len(), 1);
        assert!(left[0].contains("winsent-actor-app-test"));
        let _ = std::fs::remove_file(&tmp);
    }

    // Úklid prázdných složek fyzicky neumí smazat soubor.
    #[test]
    fn smazat_jde_jen_prazdna_slozka() {
        let d = std::env::temp_dir().join(format!("winsent-prazdna-{}", std::process::id()));
        std::fs::create_dir_all(d.join(r"a\b")).expect("složky");
        let f = d.join(r"a\soubor.txt");
        std::fs::write(&f, b"x").expect("zapsat");
        assert!(smaz_prazdnou(&d).is_err());
        assert!(f.exists(), "soubor musí přežít");
        std::fs::remove_file(&f).expect("uklidit");
        smaz_prazdnou(&d).expect("prázdná jde");
        assert!(!d.exists());
    }

    // Neexistující aplikace: ověření hlásí „už není" (nic k odinstalaci).
    #[test]
    fn verify_missing_app_is_gone() {
        let a = Action::UninstallApp {
            identity_key: "app:rozhodne neexistujici aplikace 12345".into(),
        };
        assert!(verify(&a, None));
    }
}

/// Plán úklidu záznamu po programu, který na disku není (v10).
pub fn purge_plan(action: &Action, sid: Option<&str>) -> Vec<PlanStep> {
    let Action::PurgeGhost { identity_key } = action else {
        return Vec::new();
    };
    let name = identity_key.strip_prefix("app:").unwrap_or(identity_key);
    let Some(g) = validate::ghost_entry(name, sid) else {
        return vec![PlanStep {
            description: "záznam v registru se nepodařilo najít".into(),
            reversible: true,
        }];
    };
    let mut steps = vec![PlanStep {
        description: format!("smazat záznam v registru: {}", g.key),
        reversible: false,
    }];
    match validate::uklid_slozek(&g) {
        Ok(slozky) => steps.extend(slozky.into_iter().map(|u| match u {
            Uklid::Neni(d) => PlanStep {
                description: format!("složka {d} na disku není — nic k mazání"),
                reversible: true,
            },
            Uklid::Smazat(d) => PlanStep {
                description: format!("odstranit prázdnou složku {d}"),
                reversible: false,
            },
            Uklid::Nechat(d) => PlanStep {
                description: format!("prázdná složka {d} zůstane — leží mimo tvůj profil"),
                reversible: true,
            },
        })),
        Err(why) => steps.push(PlanStep {
            description: why,
            reversible: true,
        }),
    }
    steps.push(PlanStep {
        description: "nic, v čem ještě něco je, se nemaže — vrstva to ověřuje znovu".into(),
        reversible: true,
    });
    steps
}

/// Odstraní složku, ve které nejsou žádné soubory. Záměrně jen přes
/// `remove_dir`: Windows neprázdnou složku odmítnou, takže se tudy soubor
/// nedá smazat, ani kdyby všechny kontroly předtím selhaly.
fn smaz_prazdnou(dir: &std::path::Path) -> std::io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        // Odkaz (junction) není `is_dir` — nesleduje se a složka zůstane.
        if e.file_type()?.is_dir() {
            smaz_prazdnou(&e.path())?;
        }
    }
    std::fs::remove_dir(dir)
}

/// Provedení úklidu. Volá se JEN po `Verdict::Allow`, takže existenci
/// a prázdnost už někdo ověřil — přesto se prázdnost testuje ještě
/// jednou těsně před smazáním: mezi verdiktem a zápisem může uběhnout
/// čas a soubor se v té složce mohl objevit.
pub fn purge_execute(action: &Action, sid: Option<&str>) -> (bool, String) {
    let Action::PurgeGhost { identity_key } = action else {
        return (false, "špatný typ akce".into());
    };
    let name = identity_key.strip_prefix("app:").unwrap_or(identity_key);
    let Some(g) = validate::ghost_entry(name, sid) else {
        return (false, "záznam v registru už neexistuje".into());
    };

    let mut done = Vec::new();
    // Nejdřív složky: kdyby smazání selhalo, záznam v registru zůstane
    // a uživatel to zkusí znovu. Opačné pořadí by nechalo osiřelé
    // složky bez jediné stopy, odkud byly.
    // Rozhoduje tatáž funkce jako ve validaci, znovu a čerstvě; maže se
    // jen kanonická cesta, kterou vrátila.
    let slozky = match validate::uklid_slozek(&g) {
        Ok(s) => s,
        Err(why) => return (false, why),
    };
    for u in slozky {
        let Uklid::Smazat(d) = u else { continue };
        let p = std::path::Path::new(&d);
        // Dvě složky v záznamu můžou být jedna v druhé.
        if !p.exists() {
            continue;
        }
        match smaz_prazdnou(p) {
            Ok(()) => done.push(format!("složka {d}")),
            Err(e) => return (false, format!("složku {d} nejde odstranit: {e}")),
        }
    }
    if let Err(e) = win_sys::registry::delete_key_tree(g.root, &g.key) {
        return (false, format!("klíč {} nejde smazat: {e}", g.key));
    }
    done.push(format!("klíč {}", g.key));
    (true, format!("odstraněno: {}", done.join(", ")))
}

/// Ověření: záznam v registru je pryč. Čte se ZNOVU.
pub fn purge_verify(action: &Action, sid: Option<&str>) -> bool {
    let Action::PurgeGhost { identity_key } = action else {
        return false;
    };
    let name = identity_key.strip_prefix("app:").unwrap_or(identity_key);
    validate::ghost_entry(name, sid).is_none()
}
