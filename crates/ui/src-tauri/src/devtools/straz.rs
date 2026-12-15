//! Co musí platit, než se instalátor pustí.
//!
//! Dvě věci, na kterých aktualizace na skutečném stroji padaly:
//! 1. Windows Installer umí jen jednu instalaci naráz. Druhá dostane
//!    1618 a u balíčku, který starou verzi nejdřív odebere (Java),
//!    zůstane počítač bez programu. Proto se před každým instalátorem
//!    čeká, až ten předchozí doběhne.
//! 2. Běžící program drží své soubory. Instalátor Gitu v tichém režimu
//!    kvůli jedinému bash.exe skončí kódem 1 bez vysvětlení. Proto se
//!    nejdřív podíváme, kdo ze složky běží, a řekneme to jménem.

use super::{norm, pod, DevInstall, DevTool, Prostredi};
use std::path::Path;
use win_sys::registry::{self, HKEY_LOCAL_MACHINE};

// ─────────────────────────── Windows Installer ───────────────────────────

/// Stav Windows Installeru; v testech nahrazený.
pub(super) trait StavMsi {
    /// Mutex `Global\_MSIExecute` drží probíhající instalace.
    fn mutex_drzen(&self) -> bool;
    /// Klíč `Installer\InProgress` říká, že instalace začala.
    fn rozdelana(&self) -> bool;
    /// Běží vůbec msiexec.exe?
    fn msiexec_bezi(&self) -> bool;
}

/// Pracuje teď Windows Installer? Samotný klíč InProgress nestačí: po
/// instalaci přerušené vypnutím počítače zůstane viset a blokoval by
/// všechno navždy — platí, jen když msiexec opravdu běží.
pub(super) fn msi_pracuje_podle(s: &dyn StavMsi) -> bool {
    s.mutex_drzen() || (s.rozdelana() && s.msiexec_bezi())
}

struct SkutecnyStav;

impl StavMsi for SkutecnyStav {
    fn mutex_drzen(&self) -> bool {
        use windows::core::w;
        use windows::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
        use windows::Win32::System::Threading::{
            OpenMutexW, ReleaseMutex, WaitForSingleObject, SYNCHRONIZATION_ACCESS_RIGHTS,
        };
        const SYNCHRONIZE: u32 = 0x0010_0000;
        // SAFETY: handle se vždy zavře; mutex, který jsme čekáním získali,
        // se hned na tomtéž vlákně pustí (jinak by blokoval instalace).
        unsafe {
            // Nejde otevřít = neexistuje (nikdo neinstaluje), nebo na něj
            // nemáme právo — pak rozhodne klíč InProgress.
            let Ok(h) = OpenMutexW(
                SYNCHRONIZATION_ACCESS_RIGHTS(SYNCHRONIZE),
                false,
                w!("Global\\_MSIExecute"),
            ) else {
                return false;
            };
            let drzi = WaitForSingleObject(h, 0) == WAIT_TIMEOUT;
            if !drzi {
                let _ = ReleaseMutex(h);
            }
            let _ = CloseHandle(h);
            drzi
        }
    }
    fn rozdelana(&self) -> bool {
        const K: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Installer\InProgress";
        registry::read_string(HKEY_LOCAL_MACHINE, K, "").is_some_and(|s| !s.is_empty())
            || !registry::enum_values(HKEY_LOCAL_MACHINE, K).is_empty()
    }
    fn msiexec_bezi(&self) -> bool {
        let mut buf = Vec::new();
        win_sys::proc::snapshot_processes(&mut buf)
            .is_ok_and(|p| p.iter().any(|p| p.name.eq_ignore_ascii_case("msiexec.exe")))
    }
}

pub(super) fn msi_pracuje() -> bool {
    msi_pracuje_podle(&SkutecnyStav)
}

// ─────────────────────────── zamykající procesy ───────────────────────────

/// Na koho se před spuštěním podívat.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Hlidat {
    /// Složky (normalizované), ze kterých nesmí nic běžet.
    pub koreny: Vec<String>,
    /// Jen tyhle programy (bez .exe, malými); prázdné = cokoli ze složky.
    pub jmena: &'static [&'static str],
    /// Čí soubory to jsou („Git“) a jak je uvolnit.
    pub co: String,
    pub rada: &'static str,
    /// true = nespouštět, dokud běží; false = jen upozornit.
    pub blokuje: bool,
}

const RUST: &[&str] = &[
    "rust-analyzer",
    "rust-analyzer-proc-macro-srv",
    "cargo",
    "rustc",
    "rustdoc",
    "rustup",
    "clippy-driver",
    "cargo-clippy",
    "cargo-fmt",
    "rustfmt",
];
const MSVC: &[&str] = &[
    "vctip",
    "cl",
    "link",
    "lib",
    "ml64",
    "mspdbsrv",
    "msbuild",
    "vbcscompiler",
    "devenv",
];

/// Kdo zamyká soubory při AKTUALIZACI instalace. None = není co hlídat
/// (npm, pip: přepisují skripty, ne běžící program).
pub(super) fn hlidat_pro(tool: &DevTool, inst: &DevInstall, env: &Prostredi) -> Option<Hlidat> {
    let koren = norm(&inst.root);
    let cela = |rada, blokuje| {
        (!super::obecny_koren(&koren, env)).then(|| Hlidat {
            koreny: vec![koren.clone()],
            jmena: &[],
            co: tool.name.clone(),
            rada,
            blokuje,
        })
    };
    match tool.id.as_str() {
        "git" => cela(
            "Zavři Git Bash a terminály nebo editory, které Git používají",
            true,
        ),
        "rust" | "cargo" | "rustup" => Some(Hlidat {
            koreny: vec![
                norm(&env.rustup_home().join("toolchains")),
                norm(&env.cargo_home().join("bin")),
            ],
            jmena: RUST,
            co: "Rust".into(),
            rada: "Nech doběhnout překlad a zavři editor, který spouští rust-analyzer",
            blokuje: true,
        }),
        "msvc" => Some(Hlidat {
            koreny: vec![koren],
            jmena: MSVC,
            co: tool.name.clone(),
            rada: "Zavři Visual Studio a nech doběhnout překlad (vctip.exe a mspdbsrv.exe jdou ukončit v Tasks)",
            blokuje: true,
        }),
        "node" | "java" | "python" | "go" | "deno" | "cmake" => cela(
            "Instalátor je může chtít zavřít, nebo dokončí práci až po restartu",
            false,
        ),
        _ => None,
    }
}

/// Běžící procesy: (jméno, PID, normalizovaná cesta).
pub(super) type Proces = (String, u32, String);

pub(super) fn bezici() -> Vec<Proces> {
    let mut buf = Vec::new();
    let Ok(seznam) = win_sys::proc::snapshot_processes(&mut buf) else {
        return Vec::new();
    };
    seznam
        .iter()
        .filter(|p| p.pid > 4)
        .filter_map(|p| {
            let c = win_sys::procinfo::image_path(p.pid)?;
            Some((p.name.clone(), p.pid, norm(Path::new(&c))))
        })
        .collect()
}

pub(super) fn zamykajici<'a>(h: &Hlidat, procesy: &'a [Proces]) -> Vec<&'a Proces> {
    procesy
        .iter()
        .filter(|(jm, _, cesta)| {
            let jm = jm.to_lowercase();
            let jm = jm.strip_suffix(".exe").unwrap_or(&jm);
            h.koreny.iter().any(|k| pod(cesta, k))
                && (h.jmena.is_empty() || h.jmena.contains(&jm))
        })
        .collect()
}

/// „bash.exe (PID 27072), git.exe (PID 5)“ — nejvýš osm, zbytek počtem.
pub(super) fn vypis(procesy: &[&Proces]) -> String {
    let mut s: Vec<String> = procesy
        .iter()
        .take(8)
        .map(|(jm, pid, _)| format!("{jm} (PID {pid})"))
        .collect();
    if procesy.len() > 8 {
        s.push(format!("a {} dalších", procesy.len() - 8));
    }
    s.join(", ")
}

/// None = čisto. Some((blokuje, zpráva)).
pub(super) fn zkontroluj(h: &Hlidat, procesy: &[Proces]) -> Option<(bool, String)> {
    let z = zamykajici(h, procesy);
    if z.is_empty() {
        return None;
    }
    let kdo = vypis(&z);
    Some((
        h.blokuje,
        if h.blokuje {
            format!(
                "Soubory ({}) právě používá {kdo} — instalátor by skončil chybou, takže se nespustil. {} a zkus to znovu.",
                h.co, h.rada
            )
        } else {
            format!("Pozor, právě běží {kdo}. {}.", h.rada)
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Falesny(bool, bool, bool);
    impl StavMsi for Falesny {
        fn mutex_drzen(&self) -> bool {
            self.0
        }
        fn rozdelana(&self) -> bool {
            self.1
        }
        fn msiexec_bezi(&self) -> bool {
            self.2
        }
    }

    #[test]
    fn msi_zaneprazdneny() {
        assert!(msi_pracuje_podle(&Falesny(true, false, false)));
        assert!(msi_pracuje_podle(&Falesny(false, true, true)));
        // Zbytek po přerušené instalaci bez msiexec neblokuje navždy.
        assert!(!msi_pracuje_podle(&Falesny(false, true, false)));
        // msiexec běží naprázdno (služba dojíždí), nic se neinstaluje.
        assert!(!msi_pracuje_podle(&Falesny(false, false, true)));
    }

    #[test]
    fn zamykajici_procesy_jmenem() {
        let p = |jm: &str, pid, c: &str| (jm.to_string(), pid, norm(Path::new(c)));
        let procesy = vec![
            p("bash.exe", 27072, r"C:\Program Files\Git\usr\bin\bash.exe"),
            p("gitea.exe", 5, r"C:\Program Files\Gitea\gitea.exe"),
            p("node.exe", 6, r"C:\Program Files\nodejs\node.exe"),
        ];
        let mut h = Hlidat {
            koreny: vec![norm(Path::new(r"C:\Program Files\Git"))],
            jmena: &[],
            co: "Git".into(),
            rada: "Zavři Git Bash",
            blokuje: true,
        };
        let (blok, t) = zkontroluj(&h, &procesy).unwrap();
        assert!(blok && t.contains("bash.exe (PID 27072)") && t.contains("Zavři Git Bash"), "{t}");
        assert!(!t.contains("gitea"), "{t}");
        // Jen vyjmenované programy.
        h.jmena = MSVC;
        assert_eq!(zkontroluj(&h, &procesy), None);
        h.koreny = vec![norm(Path::new(r"C:\Program Files\nodejs"))];
        h.jmena = &[];
        h.blokuje = false;
        assert!(!zkontroluj(&h, &procesy).unwrap().0);
    }
}
