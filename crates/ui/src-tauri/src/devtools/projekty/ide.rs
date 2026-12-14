//! Dev tools → Projekty: čím projekt (a soubor ze stromu) otevřít.
//!
//! Nejlepší IDE pro projekt: nejdřív stopy v projektu (`.idea` → produkt
//! JetBrains podle typu projektu, `.vscode` → VS Code a příbuzní, `*.sln`
//! → Visual Studio, projekt Unity → Rider / Visual Studio), jinak IDE,
//! které uživatel použil naposledy (čas změny jeho uživatelských dat —
//! `%APPDATA%\Code`, `%APPDATA%\JetBrains\<produkt>`…), a nakonec výchozí
//! aplikace pro zdrojový soubor. Instalace se hledají jen na známých
//! místech (Program Files, `%LOCALAPPDATA%\Programs`, JetBrains Toolbox,
//! Visual Studio z detekce nástrojů) — nic se nespouští, jen se čte disk.
//!
//! Spouští se jen na kliknutí: přímo exe IDE (žádný shell, žádné
//! ShellExecute souboru — `.exe`, `.bat` ani `.lnk` ze stromu se nikdy
//! nespustí), odpojeně od WinSentu. Cesta k souboru pochází jen z mapy id
//! uzlu → cesta, kterou vydal strom; bez IDE se soubor jen ukáže
//! v Průzkumníku (`explorer.exe /select,…`).

use super::*;
use std::time::SystemTime;

// ─────────────────────────────── IDE ───────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Rodina {
    /// VS Code, Cursor, VSCodium, Windsurf — otevírají složku.
    VsCode,
    /// Produkt JetBrains (id produktu v `Ide::id`).
    JetBrains,
    VisualStudio,
    Zed,
    Sublime,
    /// Výchozí aplikace Windows pro zdrojový soubor (jen soubory).
    Vychozi,
}

#[derive(Debug, Clone)]
pub(super) struct Ide {
    /// Stabilní: "vscode", "cursor", "idea", "rider", "vs", "zed"…
    pub(super) id: String,
    pub(super) nazev: String,
    pub(super) rodina: Rodina,
    pub(super) exe: PathBuf,
    /// Naposledy použité (čas změny uživatelských dat), unix s.
    pub(super) posledni: Option<i64>,
}

/// IDE, jak ho vidí UI.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct IdeDto {
    pub id: String,
    pub name: String,
    /// Proč zrovna tohle (pro popisek tlačítka).
    pub why: Option<String>,
}

/// Produkty JetBrains: id, název, spustitelný soubor, předpony složky
/// nastavení v `%APPDATA%\JetBrains`, jména instalačních složek.
type ProduktJb = (&'static str, &'static str, &'static str, &'static [&'static str], &'static [&'static str]);
const JETBRAINS: &[ProduktJb] = &[
    ("idea", "IntelliJ IDEA", "idea64.exe", &["IntelliJIdea", "IdeaIC"], &["IntelliJ IDEA"]),
    ("pycharm", "PyCharm", "pycharm64.exe", &["PyCharm"], &["PyCharm"]),
    ("webstorm", "WebStorm", "webstorm64.exe", &["WebStorm"], &["WebStorm"]),
    ("clion", "CLion", "clion64.exe", &["CLion"], &["CLion"]),
    ("rider", "Rider", "rider64.exe", &["Rider"], &["Rider", "JetBrains Rider"]),
    ("goland", "GoLand", "goland64.exe", &["GoLand"], &["GoLand"]),
    ("rustrover", "RustRover", "rustrover64.exe", &["RustRover"], &["RustRover"]),
    ("phpstorm", "PhpStorm", "phpstorm64.exe", &["PhpStorm"], &["PhpStorm"]),
];

fn mtime(p: &Path) -> Option<i64> {
    let m = std::fs::metadata(p).ok()?.modified().ok()?;
    m.duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs() as i64)
}

/// Nejnovější čas změny z několika míst (soubory i složky).
fn nejnovejsi(cesty: &[PathBuf]) -> Option<i64> {
    cesty.iter().filter_map(|p| mtime(p)).max()
}

/// Podsložky (jen jedna úroveň).
fn podslozky(d: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(d)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect()
}

fn jmeno(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// Rodina VS Code: (id, název, exe na známých místech, složka dat).
fn vscode_rodina(env: &Prostredi) -> Vec<Ide> {
    let la = env.localappdata.join("Programs");
    let pf = &env.programfiles;
    let kandidati: [(&str, &str, Vec<PathBuf>, &str); 4] = [
        (
            "vscode",
            "VS Code",
            {
                let mut v = vec![
                    la.join(r"Microsoft VS Code\Code.exe"),
                    pf.join(r"Microsoft VS Code\Code.exe"),
                ];
                // `code` na PATH (…\Microsoft VS Code\bin\code.cmd).
                v.extend(env.najdi("code").into_iter().filter_map(|(p, _)| {
                    Some(p.parent()?.parent()?.join("Code.exe"))
                }));
                v
            },
            "Code",
        ),
        ("cursor", "Cursor", vec![la.join(r"cursor\Cursor.exe")], "Cursor"),
        (
            "vscodium",
            "VSCodium",
            vec![la.join(r"VSCodium\VSCodium.exe"), pf.join(r"VSCodium\VSCodium.exe")],
            "VSCodium",
        ),
        ("windsurf", "Windsurf", vec![la.join(r"Windsurf\Windsurf.exe")], "Windsurf"),
    ];
    kandidati
        .into_iter()
        .filter_map(|(id, nazev, exe, data)| {
            let exe = exe.into_iter().find(|p| p.is_file())?;
            let d = env.appdata.join(data).join("User");
            Some(Ide {
                id: id.into(),
                nazev: nazev.into(),
                rodina: Rodina::VsCode,
                exe,
                posledni: nejnovejsi(&[
                    d.join(r"globalStorage\storage.json"),
                    d.join("workspaceStorage"),
                    d.join("settings.json"),
                ]),
            })
        })
        .collect()
}

/// Produkty JetBrains: Program Files\JetBrains, `%LOCALAPPDATA%\Programs`
/// (Toolbox 2) a starší Toolbox (`Toolbox\apps\<kód>\ch-0\<build>`).
fn jetbrains(env: &Prostredi) -> Vec<Ide> {
    let mut slozky: Vec<PathBuf> = Vec::new();
    for d in [
        env.programfiles.join("JetBrains"),
        env.localappdata.join("Programs"),
    ] {
        slozky.extend(podslozky(&d));
    }
    for app in podslozky(&env.localappdata.join(r"JetBrains\Toolbox\apps")) {
        for ch in podslozky(&app) {
            slozky.extend(podslozky(&ch));
        }
    }
    let nastaveni = podslozky(&env.appdata.join("JetBrains"));
    let mut out = Vec::new();
    for (id, nazev, exe, predpony, instalace) in JETBRAINS {
        // Nejnovější instalace podle času změny exe.
        let nalez = slozky
            .iter()
            .map(|d| d.join("bin").join(exe))
            .filter(|p| p.is_file())
            .filter(|p| {
                // Instalace patří produktu podle jména složky (Toolbox
                // má kódy, tam rozhoduje jméno exe).
                let d = p
                    .parent()
                    .and_then(|b| b.parent())
                    .map(jmeno)
                    .unwrap_or_default();
                instalace.iter().any(|i| d.starts_with(i))
                    || d.chars().next().is_some_and(|c| c.is_ascii_digit())
            })
            .max_by_key(|p| mtime(p).unwrap_or(0));
        let Some(exe) = nalez else { continue };
        let data: Vec<PathBuf> = nastaveni
            .iter()
            .filter(|d| {
                let j = jmeno(d);
                predpony.iter().any(|p| {
                    j.strip_prefix(p)
                        .is_some_and(|z| z.starts_with(|c: char| c.is_ascii_digit()))
                })
            })
            .flat_map(|d| [d.join(r"options\recentProjects.xml"), d.join("options")])
            .collect();
        out.push(Ide {
            id: id.to_string(),
            nazev: nazev.to_string(),
            rodina: Rodina::JetBrains,
            exe,
            posledni: nejnovejsi(&data),
        });
    }
    out
}

/// Visual Studio (devenv) z detekce nástrojů (vswhere); Build Tools IDE nemají.
fn visual_studio(env: &Prostredi) -> Option<Ide> {
    let d = super::super::detekce(false);
    let exe = d
        .tools
        .iter()
        .filter(|t| t.id == "msvc")
        .flat_map(|t| &t.installs)
        .map(|i| PathBuf::from(&i.path).join(r"Common7\IDE\devenv.exe"))
        .filter(|p| p.is_file())
        .max_by_key(|p| mtime(p).unwrap_or(0))?;
    let data: Vec<PathBuf> = podslozky(&env.localappdata.join(r"Microsoft\VisualStudio"))
        .into_iter()
        .map(|d| d.join("privateregistry.bin"))
        .collect();
    Some(Ide {
        id: "vs".into(),
        nazev: "Visual Studio".into(),
        rodina: Rodina::VisualStudio,
        exe,
        posledni: nejnovejsi(&data),
    })
}

fn ostatni(env: &Prostredi) -> Vec<Ide> {
    let mut out = Vec::new();
    if let Some(exe) = [env.localappdata.join(r"Programs\Zed\zed.exe")]
        .into_iter()
        .find(|p| p.is_file())
    {
        out.push(Ide {
            id: "zed".into(),
            nazev: "Zed".into(),
            rodina: Rodina::Zed,
            exe,
            posledni: nejnovejsi(&[env.appdata.join("Zed"), env.localappdata.join(r"Zed\db")]),
        });
    }
    if let Some(exe) = [
        env.programfiles.join(r"Sublime Text\sublime_text.exe"),
        env.programfiles.join(r"Sublime Text 3\sublime_text.exe"),
    ]
    .into_iter()
    .find(|p| p.is_file())
    {
        out.push(Ide {
            id: "sublime".into(),
            nazev: "Sublime Text".into(),
            rodina: Rodina::Sublime,
            exe,
            posledni: nejnovejsi(&[env
                .appdata
                .join(r"Sublime Text\Local\Session.sublime_session")]),
        });
    }
    out
}

/// Známé textové editory: jen ty smí být „výchozí aplikací“. Seznam
/// povolených, ne zakázaných — interpret nebo hostitel skriptů (python3.12,
/// bash, AutoHotkey…) by soubor spustil, ne otevřel, a všechny jména
/// interpretů vyjmenovat nejde.
const ZNAME_EDITORY: &[&str] = &[
    "notepad.exe", "notepad++.exe", "notepad2.exe", "notepad3.exe",
    "notepads.exe", "wordpad.exe", "write.exe", "code.exe",
    "code - insiders.exe", "vscodium.exe", "cursor.exe", "windsurf.exe",
    "zed.exe", "sublime_text.exe", "atom.exe", "kate.exe", "geany.exe",
    "emeditor.exe", "textpad.exe", "uedit64.exe", "uedit32.exe", "gvim.exe",
    "devenv.exe", "fleet.exe", "idea64.exe", "rustrover64.exe",
    "pycharm64.exe", "webstorm64.exe", "clion64.exe", "rider64.exe",
    "goland64.exe", "phpstorm64.exe",
];

/// Výchozí aplikace pro typický zdrojový soubor (jen pro otevření souboru).
fn vychozi_aplikace() -> Option<Ide> {
    use windows::core::{HSTRING, PWSTR};
    use windows::Win32::UI::Shell::{AssocQueryStringW, ASSOCF_NONE, ASSOCSTR_EXECUTABLE};
    for pripona in [".rs", ".toml", ".json", ".md", ".txt"] {
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ext = HSTRING::from(pripona);
        // SAFETY: buffer s pevnou kapacitou, délku vrací API.
        let ok = unsafe {
            AssocQueryStringW(
                ASSOCF_NONE,
                ASSOCSTR_EXECUTABLE,
                &ext,
                None,
                Some(PWSTR(buf.as_mut_ptr())),
                &mut len,
            )
        }
        .is_ok();
        if !ok {
            continue;
        }
        let konec = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let exe = PathBuf::from(String::from_utf16_lossy(&buf[..konec]));
        let jm = jmeno(&exe).to_lowercase();
        if !exe.is_file() || !ZNAME_EDITORY.contains(&jm.as_str()) {
            continue;
        }
        let nazev = exe
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        return Some(Ide {
            id: "default".into(),
            nazev: format!("{nazev} (výchozí pro {pripona})"),
            rodina: Rodina::Vychozi,
            exe,
            posledni: None,
        });
    }
    None
}

/// Všechna nalezená IDE (bez výchozí aplikace).
pub(super) fn nalezena_ide(env: &Prostredi) -> Vec<Ide> {
    let mut v = vscode_rodina(env);
    v.extend(jetbrains(env));
    v.extend(visual_studio(env));
    v.extend(ostatni(env));
    v
}

// ─────────────────────────── stopy v projektu ───────────────────────────

#[derive(Debug, Default, Clone)]
pub(super) struct Stopy {
    pub(super) idea: bool,
    pub(super) vscode: bool,
    pub(super) sln: bool,
    pub(super) unity: bool,
    /// Typy projektu (rust, node, python…) — podle nich produkt JetBrains.
    pub(super) stacky: Vec<String>,
}

pub(super) fn stopy(root: &Path, stacky: &[String]) -> Stopy {
    let mut s = Stopy {
        idea: root.join(".idea").is_dir(),
        vscode: root.join(".vscode").is_dir(),
        unity: root.join("Assets").is_dir() && root.join("ProjectSettings").is_dir(),
        stacky: stacky.to_vec(),
        ..Default::default()
    };
    s.sln = sln_projektu(root).is_some();
    s
}

/// `*.sln` / `*.slnx` v kořeni projektu.
fn sln_projektu(root: &Path) -> Option<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(root)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("sln") || x.eq_ignore_ascii_case("slnx"))
        })
        .collect();
    v.sort();
    v.into_iter().next()
}

/// Produkty JetBrains v pořadí, v jakém se pro typ projektu hodí.
fn jetbrains_pro(stacky: &[String]) -> Vec<&'static str> {
    let ma = |s: &str| stacky.iter().any(|x| x == s);
    let mut v: Vec<&'static str> = Vec::new();
    if ma("dotnet") || ma("vs") {
        v.push("rider");
    }
    if ma("rust") {
        v.extend(["rustrover", "clion"]);
    }
    if ma("python") {
        v.push("pycharm");
    }
    if ma("go") {
        v.push("goland");
    }
    if ma("cmake") {
        v.push("clion");
    }
    if ma("node") || ma("npm") || ma("pnpm") || ma("yarn") || ma("bun") || ma("deno") {
        v.push("webstorm");
    }
    // IntelliJ IDEA (Java a s pluginy skoro všechno) jako poslední.
    v.push("idea");
    v
}

/// Vybere IDE pro projekt: (index do `ide`, proč). Čistá funkce — testy.
pub(super) fn vyber(st: &Stopy, ide: &[Ide]) -> Option<(usize, String)> {
    let najdi = |id: &str| ide.iter().position(|i| i.id == id);
    let nejnovejsi_z = |f: &dyn Fn(&Ide) -> bool| {
        ide.iter()
            .enumerate()
            .filter(|(_, i)| f(i))
            .max_by_key(|(_, i)| i.posledni.unwrap_or(i64::MIN))
            .map(|(n, _)| n)
    };
    if st.unity {
        if let Some(n) = najdi("rider").or_else(|| najdi("vs")) {
            return Some((n, "projekt Unity".into()));
        }
    }
    if st.idea {
        for id in jetbrains_pro(&st.stacky) {
            if let Some(n) = najdi(id) {
                return Some((n, "projekt má .idea".into()));
            }
        }
        if let Some(n) = nejnovejsi_z(&|i| i.rodina == Rodina::JetBrains) {
            return Some((n, "projekt má .idea".into()));
        }
    }
    if st.sln {
        if let Some(n) = najdi("vs").or_else(|| najdi("rider")) {
            return Some((n, "projekt má .sln".into()));
        }
    }
    if st.vscode {
        if let Some(n) = nejnovejsi_z(&|i| i.rodina == Rodina::VsCode) {
            return Some((n, "projekt má .vscode".into()));
        }
    }
    let n = nejnovejsi_z(&|i| i.rodina != Rodina::Vychozi)?;
    let why = if ide.iter().filter(|i| i.rodina != Rodina::Vychozi).count() > 1 {
        "naposledy použité"
    } else {
        "jediné nalezené"
    };
    Some((n, why.into()))
}

// ─────────────────────────────── spuštění ───────────────────────────────

/// Spustí program odpojeně od WinSentu — bez shellu, bez konzole.
fn spust_odpojene(mut c: Command, env: &Prostredi, co: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP: IDE nepatří k WinSentu
    // a jeho konec ho nezavře.
    c.creation_flags(0x0000_0008 | 0x0000_0200);
    env.aplikuj(&mut c);
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    c.spawn()
        .map(|_| ())
        .map_err(|e| format!("{co} se nespustil: {e}"))
}

/// argv pro otevření projektu (`soubor` = None) nebo souboru v IDE.
pub(super) fn argv_ide(ide: &Ide, root: &Path, soubor: Option<&Path>) -> Vec<std::ffi::OsString> {
    let mut a: Vec<std::ffi::OsString> = Vec::new();
    match (ide.rodina, soubor) {
        // VS Code: složka + soubor = okno projektu s tím souborem.
        (Rodina::VsCode, Some(f)) => {
            a.push(root.into());
            a.push(f.into());
        }
        (Rodina::VisualStudio, Some(f)) => {
            a.push("/Edit".into());
            a.push(f.into());
        }
        (Rodina::VisualStudio, None) => {
            a.push(sln_projektu(root).unwrap_or_else(|| root.to_path_buf()).into());
        }
        (_, Some(f)) => a.push(f.into()),
        (_, None) => a.push(root.into()),
    }
    a
}

/// Soubor, kterým se projekt otevře ve výchozí aplikaci (ta složku neumí).
fn hlavni_soubor(root: &Path) -> Option<PathBuf> {
    [
        "README.md",
        "Cargo.toml",
        "package.json",
        "pyproject.toml",
        "go.mod",
        "pom.xml",
        "CMakeLists.txt",
    ]
    .iter()
    .map(|n| root.join(n))
    .find(|p| p.is_file())
}

fn explorer() -> PathBuf {
    proc_env("SystemRoot").join("explorer.exe")
}

/// Průzkumník se zvýrazněným souborem (`explorer.exe /select,"…"`).
fn ukaz_v_pruzkumniku(cesta: &Path, env: &Prostredi) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let mut c = Command::new(explorer());
    // Cesta ve Windows uvozovky obsahovat nesmí, obal je bezpečný.
    c.raw_arg(format!("/select,\"{}\"", cesta.to_string_lossy()));
    spust_odpojene(c, env, "Průzkumník")
}

/// Kořen projektu v Průzkumníku (akce „Složka“).
pub(super) fn otevri_slozku(root: &Path, env: &Prostredi) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let mut c = Command::new(explorer());
    c.raw_arg(format!("\"{}\"", root.to_string_lossy()));
    spust_odpojene(c, env, "Průzkumník")
}

/// IDE pro projekt: zvolené (`chci` = id z nabídky), jinak nejlepší.
pub(super) fn ide_pro(id: &str, chci: Option<&str>) -> Result<(PathBuf, Option<Ide>, Option<String>), String> {
    let (root, _) = koren_projektu(id)?;
    let stacky = s_cache(|c| {
        c.projekty
            .as_ref()
            .and_then(|d| d.projects.iter().find(|p| p.id == id))
            .map(|p| p.stacks.clone())
    })
    .unwrap_or_default();
    let env = Prostredi::nacti();
    let ide = nalezena_ide(&env);
    if let Some(ch) = chci {
        let i = ide.into_iter().find(|i| i.id == ch).ok_or("Tohle IDE už jsem nenašel")?;
        return Ok((root, Some(i), None));
    }
    let st = stopy(&root, &stacky);
    match vyber(&st, &ide) {
        Some((n, why)) => Ok((root, Some(ide[n].clone()), Some(why))),
        None => Ok((root, None, None)),
    }
}

/// Otevře projekt v IDE (akce „IDE“).
pub(super) fn otevri_projekt(id: &str, chci: Option<&str>) -> Result<(), String> {
    let (root, ide, _) = ide_pro(id, chci)?;
    let env = Prostredi::nacti();
    let (ide, argv) = match ide {
        Some(i) => {
            let a = argv_ide(&i, &root, None);
            (i, a)
        }
        None => {
            let i = vychozi_aplikace().ok_or("Nenašel jsem žádné IDE ani editor")?;
            let f = hlavni_soubor(&root).ok_or("Nenašel jsem žádné IDE — a výchozí aplikace složku neotevře")?;
            (i, vec![f.into()])
        }
    };
    let mut c = Command::new(&ide.exe);
    c.args(&argv).current_dir(&root);
    spust_odpojene(c, &env, &ide.nazev)
}

/// Otevře soubor ze stromu v IDE projektu; bez IDE ho ukáže v Průzkumníku.
fn otevri_soubor(id: &str, uzel: &str) -> Result<(), String> {
    let rel = s_cache(|c| c.soubory.get(id).and_then(|m| m.get(uzel)).cloned())
        .ok_or("Neznámý soubor — obnov strom")?;
    let (root, ide, _) = ide_pro(id, None)?;
    let cesta = root.join(&rel);
    // Jen obyčejný soubor uvnitř projektu (odkazy strom id nedává).
    let meta = std::fs::symlink_metadata(&cesta).map_err(|_| "Soubor už neexistuje")?;
    if !meta.is_file() {
        return Err("Tohle není obyčejný soubor".into());
    }
    let env = Prostredi::nacti();
    let ide = ide.or_else(vychozi_aplikace);
    match ide {
        Some(i) => {
            let mut c = Command::new(&i.exe);
            c.args(argv_ide(&i, &root, Some(&cesta))).current_dir(&root);
            spust_odpojene(c, &env, &i.nazev)
        }
        None => ukaz_v_pruzkumniku(&cesta, &env),
    }
}

/// Kontextová nabídka stromu: `reveal` = soubor ukázat v Průzkumníku,
/// `folder` = složku otevřít v Průzkumníku, `terminal` = terminál ve
/// složce. Cesta jen z id, které vydal strom (soubor a složka zvlášť).
fn akce_uzlu(id: &str, uzel: &str, akce: &str) -> Result<(), String> {
    let (root, _) = koren_projektu(id)?;
    let env = Prostredi::nacti();
    let mapa = |soubor: bool| {
        s_cache(|c| {
            let m = if soubor { &c.soubory } else { &c.slozky };
            m.get(id).and_then(|m| m.get(uzel)).cloned()
        })
        .map(|rel| root.join(rel))
        .ok_or("Neznámá položka — obnov strom")
    };
    match akce {
        "reveal" => {
            let p = mapa(true)?;
            if !std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_file()) {
                return Err("Soubor už neexistuje".into());
            }
            ukaz_v_pruzkumniku(&p, &env)
        }
        "folder" | "terminal" => {
            let p = mapa(false)?;
            if !std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir()) {
                return Err("Složka už neexistuje".into());
            }
            if akce == "folder" {
                otevri_slozku(&p, &env)
            } else {
                super::prehled::otevri_terminal(&p, &env)
            }
        }
        _ => Err(format!("Neznámá akce: {akce}")),
    }
}

/// Co ukáže tlačítko IDE: vybrané a ostatní nalezená.
pub(super) fn ide_akce(id: &str) -> (Option<IdeDto>, Vec<IdeDto>) {
    let Ok((_, vybrane, why)) = ide_pro(id, None) else {
        return (None, Vec::new());
    };
    let env = Prostredi::nacti();
    let mut vsechna: Vec<Ide> = nalezena_ide(&env);
    vsechna.sort_by_key(|i| std::cmp::Reverse(i.posledni.unwrap_or(i64::MIN)));
    let dto = |i: &Ide, why: Option<String>| IdeDto {
        id: i.id.clone(),
        name: i.nazev.clone(),
        why,
    };
    let v = vybrane.as_ref().map(|i| dto(i, why));
    let ostatni = vsechna
        .iter()
        .filter(|i| vybrane.as_ref().is_none_or(|v| v.id != i.id))
        .map(|i| dto(i, None))
        .collect();
    (v, ostatni)
}

// ─────────────────────────── Tauri příkazy ───────────────────────────

/// Klik na soubor ve stromu: otevřít v IDE projektu (nikdy nespustit).
/// `node` = id souboru, které vydal strom.
#[tauri::command]
pub async fn dev_project_open_file(id: String, node: String) -> Result<(), String> {
    crate::v_poolu(move || otevri_soubor(&id, &node)).await?
}

/// Kontextová nabídka stromu (ukázat soubor, otevřít složku, terminál).
#[tauri::command]
pub async fn dev_project_node_action(id: String, node: String, action: String) -> Result<(), String> {
    crate::v_poolu(move || akce_uzlu(&id, &node, &action)).await?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ide(id: &str, rodina: Rodina, posledni: Option<i64>) -> Ide {
        Ide {
            id: id.into(),
            nazev: id.into(),
            rodina,
            exe: PathBuf::from(format!(r"C:\x\{id}.exe")),
            posledni,
        }
    }

    fn st(f: impl FnOnce(&mut Stopy)) -> Stopy {
        let mut s = Stopy::default();
        f(&mut s);
        s
    }

    #[test]
    fn vyber_ide_podle_stop_a_posledniho_pouziti() {
        let v = vec![
            ide("vscode", Rodina::VsCode, Some(100)),
            ide("cursor", Rodina::VsCode, Some(300)),
            ide("idea", Rodina::JetBrains, Some(500)),
            ide("rustrover", Rodina::JetBrains, Some(50)),
            ide("pycharm", Rodina::JetBrains, Some(10)),
            ide("vs", Rodina::VisualStudio, Some(20)),
        ];
        let id = |s: &Stopy| vyber(s, &v).map(|(n, _)| v[n].id.clone());
        // Bez stop: naposledy použité.
        assert_eq!(id(&Stopy::default()).as_deref(), Some("idea"));
        // .vscode: z rodiny VS Code to naposledy použité.
        assert_eq!(id(&st(|s| s.vscode = true)).as_deref(), Some("cursor"));
        // .idea + Rust: RustRover před IntelliJ IDEA, i když je starší.
        assert_eq!(
            id(&st(|s| {
                s.idea = true;
                s.stacky = vec!["rust".into()];
            }))
            .as_deref(),
            Some("rustrover")
        );
        assert_eq!(
            id(&st(|s| {
                s.idea = true;
                s.stacky = vec!["python".into()];
            }))
            .as_deref(),
            Some("pycharm")
        );
        // .idea bez známého typu → IntelliJ IDEA.
        assert_eq!(id(&st(|s| s.idea = true)).as_deref(), Some("idea"));
        // .sln → Visual Studio; Unity → Rider, jinak VS.
        assert_eq!(id(&st(|s| s.sln = true)).as_deref(), Some("vs"));
        assert_eq!(id(&st(|s| s.unity = true)).as_deref(), Some("vs"));
        let mut v2 = v.clone();
        v2.push(ide("rider", Rodina::JetBrains, None));
        assert_eq!(
            vyber(&st(|s| s.unity = true), &v2).map(|(n, _)| v2[n].id.clone()).as_deref(),
            Some("rider")
        );
        // .vscode, ale žádné VS Code → naposledy použité ze všech.
        let jen_jb = vec![ide("webstorm", Rodina::JetBrains, Some(1))];
        assert_eq!(
            vyber(&st(|s| s.vscode = true), &jen_jb).map(|(n, w)| (n, w)),
            Some((0, "jediné nalezené".to_string()))
        );
        // Výchozí aplikace se pro projekt nikdy nevybere; nic → None.
        assert_eq!(vyber(&Stopy::default(), &[ide("default", Rodina::Vychozi, None)]), None);
        assert_eq!(vyber(&Stopy::default(), &[]), None);
    }

    #[test]
    fn argumenty_ide_bez_shellu() {
        let root = Path::new(r"C:\p\projekt");
        let f = Path::new(r"C:\p\projekt\src\main.rs");
        let os = |v: Vec<std::ffi::OsString>| v.into_iter().map(|s| s.to_string_lossy().to_string()).collect::<Vec<_>>();
        assert_eq!(os(argv_ide(&ide("vscode", Rodina::VsCode, None), root, Some(f))), [r"C:\p\projekt", r"C:\p\projekt\src\main.rs"]);
        assert_eq!(os(argv_ide(&ide("vscode", Rodina::VsCode, None), root, None)), [r"C:\p\projekt"]);
        assert_eq!(os(argv_ide(&ide("idea", Rodina::JetBrains, None), root, Some(f))), [r"C:\p\projekt\src\main.rs"]);
        assert_eq!(os(argv_ide(&ide("vs", Rodina::VisualStudio, None), root, Some(f))), ["/Edit", r"C:\p\projekt\src\main.rs"]);
        // VS bez .sln otevře složku.
        assert_eq!(os(argv_ide(&ide("vs", Rodina::VisualStudio, None), root, None)), [r"C:\p\projekt"]);
        assert!(ZNAME_EDITORY.contains(&"notepad.exe") && !ZNAME_EDITORY.contains(&"python.exe"));
        assert!(ZNAME_EDITORY.iter().all(|e| e.ends_with(".exe") && *e == e.to_lowercase()));
        assert_eq!(jetbrains_pro(&["dotnet".into()])[0], "rider");
        assert_eq!(jetbrains_pro(&[]).last(), Some(&"idea"));
    }
}
