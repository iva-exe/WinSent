//! Co po odinstalaci smí pryč: složka do koše a odkazy na ni v PATH
//! a proměnných uživatele.
//!
//! Služba schvaluje mazání jednotlivých souborů a složky odmítá vždy — to
//! tak zůstává. Tady smí do koše jediná: složka samostatné instalace
//! nástroje, kterou nikdo nespravuje. Přesouvá ji WinSent sám pod účtem
//! uživatele (stejným voláním Windows jako stránka Soubory) a zásah je
//! v historii Dev tools. Pravidla jsou proto přísnější než u souborů:
//! podle cesty (`chranena`), podle obsahu na disku (`over_obsah`) a podle
//! toho, jestli koš složku opravdu vezme (`kos_prijme`) — zakázané je
//! všechno, co nejde prokázat. Nic z toho neběží se zvýšenými právy
//! a systémové proměnné se jen ukazují.

use super::{norm, pocet_clanku, pod, proc_env, rozbal, Prostredi, KLIC_SYS_ENV};
use std::path::Path;
use win_sys::registry::{self, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

/// Místa, podle kterých se pozná chráněná složka. Všechno přes `norm`.
#[derive(Debug, Clone, Default)]
pub(super) struct Mista {
    pub systemroot: String,
    pub programfiles: Vec<String>,
    pub programdata: String,
    pub profil: String,
    pub appdata: String,
    pub localappdata: String,
    /// Kořeny Scoopu: uživatelský a společný (`scoop install -g`).
    pub scoop: Vec<String>,
    /// Kořen Chocolatey.
    pub choco: String,
    /// Složka, ze které běží WinSent.
    pub vlastni: String,
}

impl Mista {
    /// Jen proměnné (proces a registr) — levné, volá se i při skládání
    /// seznamu. Scoop a Chocolatey se hledají stejně jako v detekci
    /// (`Prostredi::scoop_koreny`): čerstvě v registru, ne v prostředí,
    /// které WinSent dostal při startu.
    pub fn nacti() -> Mista {
        let n = |v: &str| norm(&proc_env(v));
        let usr = registry::enum_values(HKEY_CURRENT_USER, "Environment");
        let sys = registry::enum_values(HKEY_LOCAL_MACHINE, KLIC_SYS_ENV);
        let surova = |n: &str| {
            usr.iter()
                .chain(&sys)
                .find(|(k, _)| k.eq_ignore_ascii_case(n))
                .map(|(_, v)| v.clone())
                .or_else(|| std::env::var(n).ok())
        };
        let spravce = |v: &str, jinak: String| {
            surova(v)
                .map(|h| norm(Path::new(&rozbal(&h, &surova))))
                .filter(|h| !h.trim().is_empty())
                .unwrap_or(jinak)
        };
        Mista {
            systemroot: n("SystemRoot"),
            programfiles: ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"]
                .iter()
                .map(|v| n(v))
                .filter(|s| !s.is_empty())
                .collect(),
            programdata: n("ProgramData"),
            profil: n("USERPROFILE"),
            appdata: n("APPDATA"),
            localappdata: n("LOCALAPPDATA"),
            scoop: vec![
                spravce("SCOOP", format!(r"{}\scoop", n("USERPROFILE"))),
                spravce("SCOOP_GLOBAL", format!(r"{}\scoop", n("ProgramData"))),
            ],
            choco: spravce("ChocolateyInstall", format!(r"{}\chocolatey", n("ProgramData"))),
            vlastni: std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(norm))
                .unwrap_or_default(),
        }
    }
}

/// Složky v kořeni kteréhokoli disku, které patří Windows nebo drží
/// programy (stejný seznam hlídá mazání souborů ve službě).
const V_KORENI: &[&str] = &[
    "windows",
    "program files",
    "program files (x86)",
    "programdata",
    "users",
    "windowsapps",
    "efi",
    "boot",
    "recovery",
    "config.msi",
    "system volume information",
    "$recycle.bin",
    "$windows.~bt",
    "$windows.~ws",
    "$getcurrent",
    "windows.old",
    "$winreagent",
    "$sysreset",
    "esd",
    "perflogs",
    "msocache",
];

/// Jména, která mívá společná složka víc programů.
const OBECNA: &[&str] = &[
    "bin", "sbin", "cmd", "scripts", ".local", "local", "share", "lib", "tools", "tool", "utils",
    "util", "programs", "program", "programy", "apps", "app", "aplikace", "opt", "dev", "sdk",
    "src", "projects", "projekty", "portable", "temp", "tmp", "shims", "software", "stuff",
    "desktop", "documents", "downloads", "plocha", "dokumenty", "onedrive",
];

/// Podle čeho se pozná, že složka patří nástroji (celé slovo ve jméně).
fn znaky(nastroj: &str) -> Vec<&str> {
    match nastroj {
        "node" => vec!["node", "nodejs"],
        "git" => vec!["git", "portablegit", "mingit"],
        "python" => vec!["python", "pypy", "miniconda", "anaconda", "miniforge"],
        "java" => vec![
            "jdk", "jre", "java", "openjdk", "temurin", "zulu", "corretto", "graalvm", "liberica",
            "semeru",
        ],
        "llvm" => vec!["llvm", "clang"],
        "mingw" => vec!["mingw", "winlibs", "w64devkit"],
        "go" => vec!["go", "golang"],
        jine => vec![jine],
    }
}

/// Slova, která se ve jménech stažených balíčků objevují vedle jména
/// nástroje (architektura, vydavatel, varianta) a nic jiného neznamenají.
const NEUTRALNI: &[&str] = &[
    "win", "windows", "x", "x64", "x86", "amd64", "arm64", "aarch64", "i686", "pc", "msvc", "gnu",
    "bin", "bit", "portable", "embed", "lts", "ce", "community", "full", "lite", "release",
    "stable", "hotspot", "openj9", "ca", "fx", "amazon", "microsoft", "eclipse", "adoptium",
    "oracle", "ibm", "open", "azul", "bellsoft", "posix", "seh", "sjlj", "dwarf", "ucrt", "mcf",
    "gcc", "rt", "se", "cli",
];

/// Číslo verze nebo jeho kousek: „21“, „17u“, „8u392“, „v20“, „b08“, „r5“.
fn je_verze(s: &str) -> bool {
    let bez = s.strip_prefix(['v', 'b', 'r', 'u']).unwrap_or(s);
    bez.starts_with(|c: char| c.is_ascii_digit())
        && bez.chars().filter(|c| !c.is_ascii_digit()).count() <= 1
        && bez.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Patří složka podle jména jen tomuhle nástroji? Po celých slovech:
/// `github` není gh, `mongo` není go a `node-projects` drží něčí práci.
/// Aspoň jedno slovo musí být nástroj (i s verzí: `python312`), ostatní
/// jen verze nebo běžné přívlastky.
fn jmeno_patri(jmeno: &str, nastroj: &str) -> bool {
    let znaky = znaky(nastroj);
    let je_znak = |s: &str| {
        znaky
            .iter()
            .any(|z| s.strip_prefix(z).is_some_and(|v| v.is_empty() || je_verze(v)))
    };
    let neutralni = |s: &str| {
        NEUTRALNI.iter().any(|n| {
            s.strip_prefix(n)
                .is_some_and(|v| v.chars().all(|c| c.is_ascii_digit()))
        })
    };
    let slova: Vec<&str> = jmeno
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    slova.iter().any(|s| je_znak(s))
        && slova.iter().all(|s| je_znak(s) || je_verze(s) || neutralni(s))
}

/// Co v kořeni instalace nástroje být musí (stačí jedna z možností) a jaké
/// složky v něm smí ležet. None = nástroj, který se do koše nedává.
#[allow(clippy::type_complexity)]
fn rozlozeni(nastroj: &str) -> Option<(&'static [&'static str], &'static [&'static str])> {
    Some(match nastroj {
        "node" => (&["node.exe"], &["node_modules", "etc", "node_cache"]),
        // Osiřelá složka verze nvm (Node.js v ní chybí).
        "npm" => (&["npm.cmd"], &["node_modules", "etc"]),
        "python" => (
            &["python.exe", "pypy.exe", "pypy3.exe"],
            &[
                "dlls", "doc", "include", "lib", "libs", "scripts", "tcl", "tools", "share", "etc",
                "man", "lib-python", "lib_pypy", "site-packages", "__pycache__",
            ],
        ),
        "java" => (
            &[r"bin\java.exe"],
            &[
                "bin", "conf", "include", "jmods", "legal", "lib", "man", "demo", "sample", "db",
                "jre", "docs", "languages", "tools",
            ],
        ),
        "go" => (
            &[r"bin\go.exe"],
            &["api", "bin", "doc", "lib", "misc", "pkg", "src", "test"],
        ),
        "git" => (
            &[r"cmd\git.exe", r"bin\git.exe"],
            &["bin", "cmd", "dev", "etc", "mingw64", "mingw32", "clangarm64", "tmp", "usr"],
        ),
        "gh" => (&["gh.exe", r"bin\gh.exe"], &["bin", "share"]),
        "llvm" => (
            &[r"bin\clang.exe"],
            &["bin", "include", "lib", "libexec", "share", "docs"],
        ),
        "mingw" => (
            &[r"bin\gcc.exe"],
            &[
                "bin", "include", "lib", "lib32", "libexec", "share", "etc", "doc", "licenses",
                "opt", "x86_64-w64-mingw32", "i686-w64-mingw32",
            ],
        ),
        "cmake" => (&[r"bin\cmake.exe"], &["bin", "doc", "man", "share"]),
        "ninja" => (&["ninja.exe"], &[]),
        "bun" => (&["bun.exe", r"bin\bun.exe"], &["bin", "install"]),
        "deno" => (&["deno.exe", r"bin\deno.exe"], &["bin"]),
        "pnpm" => (&["pnpm.exe", "pnpm.cmd", r"bin\pnpm.cmd"], &["bin", "dist", "node_modules"]),
        "yarn" => (&["yarn.cmd", r"bin\yarn.cmd"], &["bin", "lib"]),
        _ => return None,
    })
}

/// Vypadá složka na disku jako instalace toho nástroje a nic víc? Jméno
/// samo nestačí: `D:\git` může být složka s repozitáři. Čte se jen první
/// úroveň, takže to jde i při skládání seznamu.
pub(super) fn over_obsah(slozka: &Path, nastroj: &str) -> Result<(), String> {
    let kde = slozka.display();
    let Some((musi, smi)) = rozlozeni(nastroj) else {
        return Err("Nemá odinstalátor a WinSent neumí ověřit, co ve složce je".into());
    };
    if !musi.iter().any(|m| slozka.join(m).is_file()) {
        return Err(format!("Složka {kde} nevypadá jako instalace tohohle nástroje"));
    }
    // GOPATH má src, pkg i bin taky — kořen Go se pozná podle VERSION.
    if nastroj == "go" && !slozka.join("VERSION").is_file() {
        return Err(format!("Složka {kde} může být GOPATH s tvým kódem"));
    }
    let obsah = std::fs::read_dir(slozka).map_err(|e| format!("Složku {kde} nejde přečíst: {e}"))?;
    for e in obsah {
        let e = e.map_err(|e| format!("Složku {kde} nejde přečíst celou: {e}"))?;
        let jm = e.file_name().to_string_lossy().to_lowercase();
        // Všechno, co není obyčejný soubor: složky i odkazy na ně.
        if !e.file_type().is_ok_and(|t| t.is_file()) && !smi.contains(&jm.as_str()) {
            return Err(format!(
                "Ve složce {kde} je i „{}“, co k nástroji nepatří — WinSent ji do koše nedá",
                e.file_name().to_string_lossy()
            ));
        }
        if matches!(jm.as_str(), ".git" | ".svn" | ".hg") {
            return Err(format!("Složka {kde} je repozitář"));
        }
    }
    Ok(())
}

/// Je složka společná pro víc programů (kořen správce balíčků, `bin`,
/// AppData…)? Odinstalací jednoho nástroje nezmizí, takže se neslibuje,
/// že zmizí, a PATH ani proměnné mířící do ní se neuklízejí.
/// `p` = cesta nástroje, `r` = jeho kořen (obojí normalizované).
pub(super) fn spolecna(p: &str, r: &str, m: &Mista) -> bool {
    let siroka = [&m.profil, &m.appdata, &m.localappdata, &m.systemroot, &m.programdata, &m.choco]
        .into_iter()
        .chain(&m.programfiles)
        .chain(&m.scoop)
        .any(|x| pod(x, r));
    r.len() < 4
        || siroka
        || pod(p, &format!(r"{}\bin", m.choco))
        || m.scoop.iter().any(|s| pod(p, &format!(r"{s}\shims")))
        || r.ends_with(r"\winget\links")
        || r.rsplit('\\').next().is_some_and(|j| OBECNA.contains(&j))
}

/// Proč složka (normalizovaná cesta) do koše nesmí; None = textově
/// v pořádku. Disk se tu nečte — viz `over_na_disku`.
pub(super) fn chranena(p: &str, nastroj: &str, zdroj: &str, m: &Mista) -> Option<String> {
    let ne = |s: &str| Some(s.to_string());
    let casti: Vec<&str> = p.split('\\').filter(|s| !s.is_empty()).collect();
    if p.starts_with(r"\\") || !p.get(1..3).is_some_and(|s| s == r":\") {
        return ne("není na místním disku");
    }
    if casti.len() < 2 {
        return ne("je to kořen disku");
    }
    if pod(p, &m.systemroot) {
        return ne("patří Windows");
    }
    if m.programfiles.iter().any(|f| pod(p, f)) {
        return ne("je v Program Files, ale odinstalátor v systému nemá — WinSent tam nic nemaže");
    }
    let v_profilu = pod(p, &m.profil);
    if V_KORENI.contains(&casti[1]) && !v_profilu {
        return ne("leží ve složce, kterou spravují Windows");
    }
    if casti.contains(&"windowsapps") || p.contains(r"\steamapps\common\") {
        return ne("patří aplikaci, která se odebírá jinde");
    }
    if !m.vlastni.is_empty() && (pod(p, &m.vlastni) || pod(&m.vlastni, p)) {
        return ne("je v ní WinSent");
    }
    if m.scoop.iter().chain([&m.choco]).any(|s| pod(p, s) || pod(s, p)) {
        return ne("patří správci balíčků");
    }
    // Profil, AppData, Plocha… a cokoli, co je obsahuje.
    let ll = m.localappdata.clone();
    let mut vzacne = vec![
        m.profil.clone(),
        m.appdata.clone(),
        ll.clone(),
        format!(r"{}\appdata", m.profil),
        format!(r"{}\appdata\locallow", m.profil),
        format!(r"{ll}\programs"),
        format!(r"{ll}\packages"),
        format!(r"{ll}\microsoft"),
        format!(r"{ll}\temp"),
        format!(r"{}\microsoft", m.appdata),
        m.programdata.clone(),
    ];
    for s in ["desktop", "documents", "downloads", "pictures", "music", "videos", "onedrive"] {
        vzacne.push(format!(r"{}\{s}", m.profil));
    }
    if vzacne.iter().any(|v| v.len() > 3 && pod(v, p)) {
        return ne("je to společná složka, ne jen tenhle nástroj");
    }
    for s in [format!(r"{ll}\microsoft"), format!(r"{}\microsoft", m.appdata), format!(r"{ll}\packages")] {
        if pod(p, &s) {
            return ne("leží mezi daty Windows");
        }
    }
    let jmeno = casti[casti.len() - 1];
    // Stejné pravidlo jako v lib/mandatory.js a ve službě: tečková složka
    // přímo v profilu drží i nastavení, balíčky a data nástroje.
    if casti.len() == 4 && v_profilu && jmeno.starts_with('.') {
        return ne("drží i nastavení a data nástroje přímo v profilu — tu WinSent nemaže");
    }
    if OBECNA.contains(&jmeno) {
        return ne("je to společná složka, ne jen tenhle nástroj");
    }
    // Složka verze nvm (`nvm\v14.16.1`) jméno nástroje nemá, ale její tvar
    // je jednoznačný.
    let verze_nvm = zdroj == "nvm"
        && jmeno.strip_prefix('v').is_some_and(|v| v.split('.').count() == 3);
    if !verze_nvm && !jmeno_patri(jmeno, nastroj) {
        return ne("podle jména nejde poznat, že patří jen tomuhle nástroji");
    }
    debug_assert!(pocet_clanku(p) >= 2);
    None
}

/// Kontrola na disku těsně před přesunem: složka existuje a žádný článek
/// cesty není odkaz — přes junction by do koše odešlo něco jiného, než
/// co uživatel viděl.
pub(super) fn over_na_disku(slozka: &Path) -> Result<(), String> {
    use win_sys::fspath::{reparse, tag_neodkazuje, Odkaz};
    if !slozka.is_dir() {
        return Err(format!("Složka {} už neexistuje", slozka.display()));
    }
    let mut p: Option<&Path> = Some(slozka);
    while let Some(d) = p.filter(|d| d.parent().is_some()) {
        match reparse(&d.to_string_lossy()) {
            Odkaz::Zadny => {}
            Odkaz::Tag(t) if tag_neodkazuje(t) => {}
            Odkaz::Tag(_) => {
                return Err(format!(
                    "{} je odkaz jinam — WinSent ho do koše nepřesune",
                    d.display()
                ))
            }
            Odkaz::Necitelne => return Err(format!("{} nejde přečíst", d.display())),
        }
        p = d.parent();
    }
    Ok(())
}

// ─────────────────────────── PATH a proměnné ───────────────────────────

/// Míří hodnota (nerozbalená, klidně v uvozovkách) do složky?
fn miri(hodnota: &str, koren: &str, hledej: &dyn Fn(&str) -> Option<String>) -> bool {
    let h = rozbal(hodnota.trim().trim_matches('"'), hledej);
    !h.contains(';') && pod(&norm(Path::new(h.trim())), koren)
}

/// Proměnné nvm-windows. Ukazují na místo, kam nvm dává odkaz na zvolenou
/// verzi — i když tam zrovna leží Node.js z instalátoru. Patří nvm, takže
/// odinstalace jednoho Node.js je nechává být, jinak by `nvm use` přestal
/// fungovat.
const NVM: [&str; 2] = ["NVM_HOME", "NVM_SYMLINK"];

/// Kořeny správců balíčků: patří všem jejich programům, ne jednomu.
const SPRAVCI: [&str; 3] = ["ChocolateyInstall", "SCOOP", "SCOOP_GLOBAL"];

/// Položka PATH zapsaná přes proměnnou nvm (`%NVM_SYMLINK%`).
fn pres_nvm(polozka: &str) -> bool {
    let p = polozka.to_ascii_uppercase();
    NVM.iter().any(|n| p.contains(&format!("%{n}%")))
}

/// PATH bez položek mířících do `koren` (normalizovaný). Ostatní zůstanou
/// znak po znaku — i s proměnnými, pořadím a prázdnými položkami.
pub(super) fn path_bez(
    path: &str,
    koren: &str,
    hledej: &dyn Fn(&str) -> Option<String>,
) -> (String, Vec<String>) {
    let mut pryc = Vec::new();
    let zbytek: Vec<&str> = path
        .split(';')
        .filter(|c| {
            let m = !c.trim().is_empty() && !pres_nvm(c) && miri(c, koren, hledej);
            if m {
                pryc.push(c.trim().to_string());
            }
            !m
        })
        .collect();
    (zbytek.join(";"), pryc)
}

/// Proměnné, které se samy nikdy nemažou, i kdyby do složky mířily.
pub(super) fn nesmi_pryc(nazev: &str) -> bool {
    ["path", "pathext", "temp", "tmp", "psmodulepath", "comspec", "onedrive"]
        .iter()
        .chain(&NVM)
        .chain(&SPRAVCI)
        .any(|n| n.eq_ignore_ascii_case(nazev))
}

/// Hodnota proměnné uživatele tak, jak je v registru (bez rozbalení),
/// a jestli je REG_EXPAND_SZ.
fn cti_hkcu(nazev: &str) -> Option<(String, bool)> {
    use windows::core::HSTRING;
    use windows::Win32::System::Registry::{
        RegGetValueW, REG_EXPAND_SZ, REG_VALUE_TYPE, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ,
        RRF_RT_REG_SZ,
    };
    let (k, n) = (HSTRING::from("Environment"), HSTRING::from(nazev));
    let priznaky = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    let mut len = 0u32;
    let mut typ = REG_VALUE_TYPE::default();
    // SAFETY: dvoufázové čtení podle kontraktu RegGetValueW; buffer má
    // délku, kterou vrátilo první volání.
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, &k, &n, priznaky, None, None, Some(&mut len))
            .ok()
            .ok()?;
        let mut buf = vec![0u16; (len as usize).div_ceil(2)];
        RegGetValueW(
            HKEY_CURRENT_USER,
            &k,
            &n,
            priznaky,
            Some(&mut typ),
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut len),
        )
        .ok()
        .ok()?;
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        // Neplatné UTF-16 by se zpátky zapsalo poškozené — radši nesahat.
        let s = String::from_utf16(&buf[..end]).ok()?;
        Some((s, typ == REG_EXPAND_SZ))
    }
}

/// Zapíše (Some) nebo smaže (None) proměnnou uživatele. Jen
/// HKCU\Environment — systémové proměnné WinSent nemění nikdy.
fn pis_hkcu(nazev: &str, hodnota: Option<(&str, bool)>) -> Result<(), String> {
    use windows::core::HSTRING;
    use windows::Win32::System::Registry::{
        RegDeleteKeyValueW, RegSetKeyValueW, REG_EXPAND_SZ, REG_SZ,
    };
    let (k, n) = (HSTRING::from("Environment"), HSTRING::from(nazev));
    // SAFETY: řetězce žijí po celé volání, délka je v bajtech i s nulou.
    let r = unsafe {
        match hodnota {
            Some((h, expand)) => {
                let w: Vec<u16> = h.encode_utf16().chain(std::iter::once(0)).collect();
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    &k,
                    &n,
                    if expand { REG_EXPAND_SZ } else { REG_SZ }.0,
                    Some(w.as_ptr() as *const _),
                    (w.len() * 2) as u32,
                )
            }
            None => RegDeleteKeyValueW(HKEY_CURRENT_USER, &k, &n),
        }
    };
    r.ok()
        .map_err(|e| format!("Proměnnou {nazev} nejde změnit: {e}"))
}

/// Řekne běžícím programům (Průzkumník, nové terminály), že se proměnné
/// změnily — jinak by změna platila až po odhlášení.
fn ohlas_zmenu() {
    use windows::core::w;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
    };
    // SAFETY: statický řetězec; časový limit, ať zaseknuté okno nedrží nás.
    unsafe {
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(w!("Environment").as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            2000,
            None,
        );
    }
}

/// Uklidí odkazy na `slozka` z PATH a proměnných uživatele. Čte registr
/// znovu — mezitím ho mohl změnit sám odinstalátor. `hlas` dostane, co se
/// změnilo, i s původní hodnotou PATH, ať jde vrátit.
pub(super) fn uklid_uzivatele(
    slozka: &Path,
    path: bool,
    promenne: bool,
    hlas: &mut dyn FnMut(String),
) -> Result<(), String> {
    let koren = norm(slozka);
    // Stejné rozbalení jako v okně (uživatel, čerstvě systém, proces):
    // JAVA_HOME z doby, kdy WinSent startoval, by odebral i položku,
    // kterou okno neukázalo.
    let env = Prostredi::nacti();
    let hledej = |n: &str| env.prom(n);
    let mut zmena = false;
    if path {
        if let Some((puvodni, expand)) = cti_hkcu("Path") {
            let (nova, pryc) = path_bez(&puvodni, &koren, &hledej);
            if !pryc.is_empty() {
                hlas(format!("Původní PATH uživatele: {puvodni}"));
                pis_hkcu("Path", Some((&nova, expand)))?;
                zmena = true;
                for p in pryc {
                    hlas(format!("Odebráno z PATH uživatele: {p}"));
                }
            }
        }
    }
    if promenne {
        for (nazev, _) in win_sys::registry::enum_values(HKEY_CURRENT_USER, "Environment") {
            if nesmi_pryc(&nazev) {
                continue;
            }
            let Some((h, _)) = cti_hkcu(&nazev) else {
                continue;
            };
            if miri(&h, &koren, &hledej) {
                pis_hkcu(&nazev, None)?;
                zmena = true;
                hlas(format!("Odebrána proměnná uživatele {nazev} = {h}"));
            }
        }
    }
    if zmena {
        ohlas_zmenu();
    } else {
        hlas("PATH ani proměnné uživatele už na instalaci neodkazují".into());
    }
    Ok(())
}

/// Nastavení koše pro disk složky.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Kos {
    /// Pevný disk: výměnné a síťové koš nemají, Windows z nich mažou hned.
    pevny: bool,
    /// „Soubory nepřesouvat do koše“ ve vlastnostech koše nebo v zásadách.
    vypnuty: bool,
    strop_mb: Option<u64>,
}

fn kos_prijme_podle(k: Kos, velikost: Option<u64>) -> Result<(), String> {
    if !k.pevny {
        return Err("Disk se složkou nemá koš — smazala by se natrvalo, takže ji WinSent nechá být".into());
    }
    if k.vypnuty {
        return Err("Koš je na tomhle disku vypnutý — složka by se smazala natrvalo, takže ji WinSent nechá být".into());
    }
    match (velikost, k.strop_mb) {
        (Some(v), Some(s)) if v > s << 20 => Err(format!(
            "Složka se do koše nevejde (má {} MB, koš {s} MB) — smazala by se natrvalo, takže ji WinSent nechá být",
            v >> 20
        )),
        _ => Ok(()),
    }
}

fn nastaveni_kose(slozka: &Path) -> Kos {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumeNameForVolumeMountPointW};
    const DRIVE_FIXED: u32 = 3;
    const ZASADY: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
    let disk: String = slozka.to_string_lossy().chars().take(2).collect();
    let koren = HSTRING::from(format!(r"{disk}\"));
    let mut jmeno = [0u16; 64];
    // SAFETY: řetězec žije po celé volání, buffer má délku podle slice.
    let (pevny, svazek) = unsafe {
        (
            GetDriveTypeW(&koren) == DRIVE_FIXED,
            GetVolumeNameForVolumeMountPointW(&koren, &mut jmeno).is_ok(),
        )
    };
    let konec = jmeno.iter().position(|&c| c == 0).unwrap_or(jmeno.len());
    let text = String::from_utf16_lossy(&jmeno[..konec]);
    // \\?\Volume{guid}\ → {guid}
    let guid = text
        .find('{')
        .zip(text.find('}'))
        .filter(|_| svazek)
        .map(|(a, b)| text[a..=b].to_string())
        .unwrap_or_default();
    let k = format!(
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{guid}"
    );
    let cti = |v: &str| {
        (!guid.is_empty())
            .then(|| registry::read_u64(HKEY_CURRENT_USER, &k, v))
            .flatten()
    };
    Kos {
        pevny,
        vypnuty: cti("NukeOnDelete") == Some(1)
            || [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
                .into_iter()
                .any(|h| registry::read_u64(h, ZASADY, "NoRecycleFiles") == Some(1)),
        strop_mb: cti("MaxCapacity"),
    }
}

/// Vezme koš složku? Windows by se jinak zeptaly, jestli ji smazat
/// natrvalo — a okno slibuje, že jde vrátit.
pub(super) fn kos_prijme(slozka: &Path, velikost: Option<u64>) -> Result<(), String> {
    kos_prijme_podle(nastaveni_kose(slozka), velikost)
}

/// Co přesun doopravdy udělal. Rozhoduje disk a hlášení Windows po
/// položkách, ne návratový kód; „v koši“ se tvrdí, jen když to řekly.
fn popis_presunu(
    kde: &str,
    zbylo: bool,
    r: &Result<win_sys::recycle::Recycled, win_sys::Error>,
) -> Result<String, String> {
    match r {
        Err(e) => Err(format!("Složka {kde}: přesun do koše selhal: {e}")),
        Ok(r) if r.aborted && zbylo => Err(format!("Složka {kde} zůstala na místě — přesun jsi zrušil")),
        Ok(_) if zbylo => Err(format!(
            "Složka {kde} nebo její část zůstala na místě — něco z ní nejspíš používá jiný program"
        )),
        Ok(r) if r.natrvalo > 0 => Ok(format!(
            "{kde}: smazáno natrvalo — do koše se nevešla a smazání jsi potvrdil v dotazu Windows"
        )),
        Ok(r) if r.v_kosi > 0 => Ok(format!("{kde}: přesunuto do koše, odkud jde obnovit")),
        Ok(_) => Ok(format!("{kde}: odstraněno, ale Windows nepotvrdily, že je v koši")),
    }
}

/// Přesun složky samostatné instalace do koše přihlášeného uživatele.
/// Cestu schválilo `chranena`; disk se ověří znovu těsně předtím —
/// mezi potvrzením a spuštěním se mohl změnit.
pub(super) fn do_kose(slozka: &Path, nastroj: &str, okno: Option<isize>) -> Result<String, String> {
    over_na_disku(slozka)?;
    over_obsah(slozka, nastroj)?;
    kos_prijme(slozka, None)?;
    // Vlastní vlákno: IFileOperation chce STA (viz delete_to_recycle_blok).
    let cesty = vec![slozka.to_string_lossy().to_string()];
    let r = std::thread::spawn(move || win_sys::recycle::to_recycle_bin(&cesty, okno))
        .join()
        .map_err(|_| "přesun do koše spadl".to_string())?;
    popis_presunu(&slozka.display().to_string(), slozka.exists(), &r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mista() -> Mista {
        Mista {
            systemroot: r"c:\windows".into(),
            programfiles: vec![r"c:\program files".into(), r"c:\program files (x86)".into()],
            programdata: r"c:\programdata".into(),
            profil: r"c:\users\x".into(),
            appdata: r"c:\users\x\appdata\roaming".into(),
            localappdata: r"c:\users\x\appdata\local".into(),
            scoop: vec![r"c:\users\x\scoop".into(), r"e:\scoop-vse".into()],
            choco: r"c:\programdata\chocolatey".into(),
            vlastni: r"d:\winsent-node\app".into(),
        }
    }

    #[test]
    fn do_kose_jen_vlastni_slozka_nastroje() {
        let m = mista();
        let z = |p: &str, t: &str, s: &str| chranena(p, t, s, &m);
        for (p, t, s) in [
            (r"c:\users\x\.jdks\corretto-17", "java", "standalone"),
            (r"d:\node23", "node", "standalone"),
            (r"c:\jdk-21.0.2", "java", "standalone"),
            (r"c:\users\x\appdata\local\programs\python\python312", "python", "standalone"),
            (r"c:\users\x\appdata\roaming\nvm\v14.16.1", "npm", "nvm"),
            (r"d:\node-v20.10.0-win-x64", "node", "standalone"),
            (r"d:\openjdk17u-jdk_x64_windows_hotspot_17.0.9_9", "java", "standalone"),
            (r"d:\zulu21.30.15-ca-jdk21.0.1-win_x64", "java", "standalone"),
            (r"d:\jdk8u392-b08", "java", "standalone"),
            (r"d:\clang+llvm-18.1.8-x86_64-pc-windows-msvc", "llvm", "standalone"),
            (r"d:\mingw64", "mingw", "standalone"),
            (r"d:\portablegit", "git", "standalone"),
            (r"d:\go1.22.1", "go", "standalone"),
            (r"d:\gh_2.40.0_windows_amd64", "gh", "standalone"),
        ] {
            assert_eq!(z(p, t, s), None, "{p}");
        }
        for (p, t) in [
            (r"c:", "node"),
            (r"c:\windows\node", "node"),
            (r"c:\windows", "node"),
            (r"c:\program files\nodejs", "node"),
            (r"c:\program files", "node"),
            (r"d:\program files\node", "node"),
            (r"c:\programdata\node", "node"),
            (r"c:\users", "node"),
            (r"c:\users\x", "node"),
            (r"c:\users\node", "node"),
            (r"c:\users\x\appdata", "node"),
            (r"c:\users\x\appdata\local", "node"),
            (r"c:\users\x\appdata\local\programs", "node"),
            (r"c:\users\x\appdata\local\microsoft\node", "node"),
            (r"c:\users\x\appdata\roaming", "node"),
            (r"c:\users\x\documents", "node"),
            (r"c:\users\x\.local", "deno"),
            (r"c:\users\x\.bun", "bun"),
            (r"c:\users\x\.cargo", "rust"),
            (r"c:\tools", "node"),
            (r"d:\moje-vec", "node"),
            (r"d:\winsent-node", "node"),
            (r"d:\winsent-node\app\node", "node"),
            (r"\\server\sdilena\node", "node"),
            (r"d:\steamapps\common\node", "node"),
            (r"c:\$recycle.bin\node", "node"),
            (r"", "node"),
            // Jméno nástroje jen jako kus slova, nebo vedle cizího slova.
            (r"d:\github", "gh"),
            (r"c:\users\x\documents\github", "gh"),
            (r"d:\mongo", "go"),
            (r"d:\django", "go"),
            (r"d:\node-projects", "node"),
            (r"d:\node-red", "node"),
            (r"d:\python-skripty", "python"),
            (r"d:\javascript", "java"),
            (r"e:\scoop-vse\node", "node"),
        ] {
            assert!(z(p, t, "standalone").is_some(), "{p}");
        }
        // Tvar verze nvm platí jen pro nvm.
        assert!(z(r"d:\v14.16.1", "npm", "standalone").is_some());
    }

    #[test]
    fn obsah_slozky_musi_byt_jen_nastroj() {
        let t = std::env::temp_dir().join(format!("ws-obsah-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let soubor = |p: &str| {
            let f = t.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, "").unwrap();
        };
        soubor(r"node\node.exe");
        soubor(r"node\node_modules\npm\package.json");
        let node = t.join("node");
        assert_eq!(over_obsah(&node, "node"), Ok(()));
        assert!(over_obsah(&node, "java").is_err(), "jiný nástroj");
        assert!(over_obsah(&node, "docker").is_err(), "neznámé rozložení");
        soubor(r"node\muj-projekt\index.js");
        assert!(over_obsah(&node, "node").unwrap_err().contains("muj-projekt"));
        // Složka s repozitáři, ve které leží i gh.exe.
        soubor(r"gh\gh.exe");
        assert_eq!(over_obsah(&t.join("gh"), "gh"), Ok(()));
        soubor(r"gh\.git\config");
        assert!(over_obsah(&t.join("gh"), "gh").is_err());
        // GOPATH vypadá jako Go, ale nemá VERSION.
        soubor(r"go\bin\go.exe");
        soubor(r"go\src\muj\main.go");
        assert!(over_obsah(&t.join("go"), "go").unwrap_err().contains("GOPATH"));
        soubor(r"go\VERSION");
        assert_eq!(over_obsah(&t.join("go"), "go"), Ok(()));
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn kos_jen_kdyz_slozku_vezme() {
        let k = Kos {
            pevny: true,
            vypnuty: false,
            strop_mb: Some(100),
        };
        assert_eq!(kos_prijme_podle(k, Some(50 << 20)), Ok(()));
        assert_eq!(kos_prijme_podle(k, None), Ok(()));
        assert!(kos_prijme_podle(k, Some(101 << 20)).unwrap_err().contains("nevejde"));
        assert!(kos_prijme_podle(Kos { vypnuty: true, ..k }, None).is_err());
        assert!(kos_prijme_podle(Kos { pevny: false, ..k }, None).is_err());

        let r = |aborted, v_kosi, natrvalo| {
            Ok(win_sys::recycle::Recycled {
                aborted,
                v_kosi,
                natrvalo,
            })
        };
        assert!(popis_presunu("x", false, &r(false, 1, 0)).unwrap().contains("jde obnovit"));
        assert!(popis_presunu("x", false, &r(false, 0, 1)).unwrap().contains("natrvalo"));
        assert!(popis_presunu("x", false, &r(false, 0, 0)).unwrap().contains("nepotvrdily"));
        assert!(popis_presunu("x", true, &r(true, 0, 0)).unwrap_err().contains("zrušil"));
        assert!(popis_presunu("x", true, &r(false, 1, 0)).is_err());
    }

    #[test]
    fn path_bez_odinstalovane_slozky() {
        let h = |n: &str| (n.eq_ignore_ascii_case("USERPROFILE")).then(|| r"C:\Users\X".to_string());
        let p = r#"%USERPROFILE%\bin;C:\Users\X\.bun\bin;;"C:\Users\X\.bun\bin\";%USERPROFILE%\.bun\bin;C:\Users\X\.bunny\bin;"#;
        let (n, pryc) = path_bez(p, r"c:\users\x\.bun", &h);
        assert_eq!(n, r"%USERPROFILE%\bin;;C:\Users\X\.bunny\bin;");
        assert_eq!(pryc.len(), 3);
        // Nic nemíří do složky: beze změny znak po znaku.
        let (n, pryc) = path_bez(p, r"c:\jinde", &h);
        assert_eq!((n.as_str(), pryc.len()), (p, 0));
        assert!(path_bez(p, "", &h).1.is_empty(), "prázdný kořen nic neodebere");
        assert!(miri(r"C:\jdk-21\", r"c:\jdk-21", &h));
        assert!(!miri(r"C:\jdk-21;C:\x", r"c:\jdk-21", &h), "seznam se nemaže");
        assert!(nesmi_pryc("Path") && !nesmi_pryc("JAVA_HOME"));
        // nvm: proměnné i položka PATH přes ně zůstanou, přímá cesta ne.
        let nvm = |n: &str| (n == "NVM_SYMLINK").then(|| r"C:\nodejs".to_string());
        let (n, pryc) = path_bez(r"C:\nodejs;%NVM_SYMLINK%", r"c:\nodejs", &nvm);
        assert_eq!((n.as_str(), pryc.len()), ("%NVM_SYMLINK%", 1));
        assert!(nesmi_pryc("NVM_SYMLINK") && nesmi_pryc("nvm_home"));
        assert!(nesmi_pryc("ChocolateyInstall") && nesmi_pryc("SCOOP"));
    }

    #[test]
    fn na_disku_bez_odkazu() {
        let t = std::env::temp_dir().join(format!("ws-kos-node-{}", std::process::id()));
        assert!(over_na_disku(&t).is_err(), "neexistuje");
        std::fs::create_dir_all(&t).unwrap();
        assert_eq!(over_na_disku(&win_sys_dlouha(&t)), Ok(()));
        let _ = std::fs::remove_dir_all(&t);
    }
    fn win_sys_dlouha(p: &Path) -> std::path::PathBuf {
        win_sys::fspath::full_long_path(&p.to_string_lossy())
            .map(Into::into)
            .unwrap_or_else(|| p.to_path_buf())
    }
}
