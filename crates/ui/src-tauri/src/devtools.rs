//! Vývojářské nástroje — stránka /devtools (ve výchozím stavu vypnutá).
//!
//! Co tu je: zjištění nainstalovaných vývojářských nástrojů (správci
//! balíčků, git, Java, Rust, Node.js, Python, C/C++…), jejich verzí a míst,
//! kontrola, jestli je venku novější verze, a konzole, která na výslovné
//! kliknutí uživatele spustí aktualizační příkaz.
//!
//! Proč v UI a ne ve službě: služba běží jako SYSTEM v session 0 a neviděla
//! by uživatelův PATH, HKCU ani instalace v profilu (rustup, nvm, scoop).
//! A aktualizace mají běžet pod uživatelem — přesně tak, jako kdyby příkaz
//! napsal do terminálu sám. Žádné zvyšování práv: co potřebuje správce,
//! vyvolá si UAC samo.
//!
//! Bezpečnost: příkaz se skládá JEN tady, z pevných šablon, z cest, které
//! našla detekce, a z ID balíčků, která prošla `platne_id`. UI posílá jen
//! `tool_id` + `install_key` — klíč do vlastní cache — a k tomu zobrazený
//! příkaz, který se jen porovná s nově sestaveným (spustí se jen to, co
//! uživatel viděl); text z UI se do příkazové řádky nedostane nikdy.
//! Jediná cesta UI → proces je stdin už
//! běžícího příkazu (odpovědi na „[Y/n]“), což je totéž, co psaní do
//! terminálu.
//!
//! Lehkost: nic neběží na pozadí. Detekce i kontrola jedou jen na vyžádání
//! z otevřené stránky; detekce se drží v cache do vynuceného obnovení,
//! kontrola aktualizací hodinu. Verze se zjišťují souběžně (nejvýš
//! `VLAKEN` procesů naráz), každá s krátkým limitem.

use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering as AtomOrd};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use win_sys::registry::{self, RegKey, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

// Podstránky Dev tools. Jsou to podmoduly, ne samostatné moduly vedle:
// sdílí s nástroji prostředí nového terminálu (`Prostredi`), spouštění
// bez okna s limitem a Job objectem (`spust_syrove`) a výsledek detekce
// (kde je git, npm, python…) — a jako potomci k tomu vidí bez toho,
// aby se cokoli z tohohle modulu otevíralo zbytku aplikace.
mod beh;
mod cesty;
pub mod historie;
pub mod knihovny;
mod npm;
pub mod odinstalace;
pub mod projekty;
mod straz;
pub mod system;
pub(crate) mod tajne;
mod vysledek;

use beh::{posli_stdin, spust_plan, spust_text, zastav, Krok, Odesilatel, Plan, Udalost};

// ─────────────────────────────── DTO ───────────────────────────────

/// Odpověď `query_devtools` / `check_devtool_updates`.
#[derive(Debug, Clone, Serialize)]
pub struct DevToolsDto {
    pub tools: Vec<DevTool>,
    /// Kdy proběhla detekce (unix sekundy).
    pub scanned_ts: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct DevTool {
    /// Stabilní: "git", "node", "python", "java", "rustup", "npm"…
    pub id: String,
    /// pm | vcs | lang | cpp | ost
    pub category: String,
    pub name: String,
    pub installs: Vec<DevInstall>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DevInstall {
    /// Stabilní v rámci nástroje (hash cesty, u VS instanceId).
    pub key: String,
    pub version: Option<String>,
    /// Spustitelný soubor, nebo složka instalace (Java, toolchain, SDK).
    pub path: String,
    /// Tuhle instalaci spustí nový terminál (první výskyt na PATH).
    pub active: bool,
    /// Kdo ji spravuje: "winget:<Id>", "scoop:<app>", "choco:<pkg>",
    /// "rustup", "nvm", "npm", "corepack", "Microsoft Store",
    /// "Visual Studio", "installer", "standalone".
    pub source: Option<String>,
    /// Česky „kde se používá“: PATH, proměnné prostředí, příslušnost
    /// k jinému nástroji, běžící procesy.
    pub usage: Vec<String>,
    /// Vyplní jen kontrola aktualizací.
    pub update: Option<UpdateInfo>,
    /// Pořadí první složky PATH, ve které instalace leží (1 = první
    /// položka PATH). None = na PATH není. Podle něj UI vysvětluje, proč
    /// terminál spustí zrovna tuhle verzi a které jsou zastíněné.
    pub path_pos: Option<u32>,
    /// Ta složka PATH.
    pub path_dir: Option<String>,
    /// Nabízí se „Aktualizovat balíčky“ (správce balíčků / toolchain —
    /// jedním příkazem všechno, co spravuje). Příkaz sestaví až
    /// `prikaz_vse_pro`.
    pub update_all: bool,
    /// Instalace je rozbitá (npm, které na svém Node.js nepoběží; složka
    /// nvm bez node.exe…) — česky, celou větou. Aktualizace se pak
    /// nenabízí, nebo se nabízí opravný příkaz.
    pub problem: Option<String>,
    /// Jde instalaci odinstalovat (koš u řádku) a čím; vyplní `sloz`.
    pub uninstall: Option<odinstalace::OdinstInfo>,
    /// Položka „Aplikace a funkce“, pod kterou instalace leží (jméno,
    /// verze) — kontrola podle ní páruje řádek `winget list`, když ID
    /// z katalogu nesedí.
    #[serde(skip)]
    arp: Option<(String, Option<String>)>,
    /// Co se spouští (sonda verze, aktualizační příkaz). Do UI nejde.
    #[serde(skip)]
    exe: Option<PathBuf>,
    /// Kořen instalace — proti němu se páruje PATH, proměnné, procesy.
    #[serde(skip)]
    root: PathBuf,
    /// Odinstalátor z „Aplikací a funkcí“ — jen když pod položkou leží
    /// právě tahle instalace (ne víc instalací téhož nástroje).
    #[serde(skip)]
    arp_odinst: Option<odinstalace::ArpOdinst>,
    /// Co k instalaci říkají „Aplikace a funkce“ kromě odinstalátoru —
    /// podle toho se pozná, jestli ji správce smí odebrat.
    #[serde(skip)]
    arp_stav: odinstalace::ArpStav,
    /// Jméno řádku `winget list`, ze kterého kontrola vzala winget ID.
    #[serde(skip)]
    winget_nazev: Option<String>,
    /// Jak opravit rozbité npm: node.exe a npm-cli.js přibalené k Node.js,
    /// který ho spouští, a verze npm, která s ním poběží jistě.
    #[serde(skip)]
    oprava_npm: Option<npm::OpravaNpm>,
    /// npm: kam ukládá globální balíčky, když to není jeho vlastní složka
    /// (npmrc přibalené k Node.js posílá `npm -g` do %APPDATA%\npm).
    #[serde(skip)]
    npm_prefix: Option<PathBuf>,
    /// NVM_SYMLINK ukazuje na složku téhle (ne-nvm) instalace Node.js.
    #[serde(skip)]
    nvm_symlink: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct UpdateInfo {
    /// None = nejnovější verzi se nepodařilo zjistit („nelze ověřit“).
    pub latest: Option<String>,
    pub outdated: bool,
    /// Zobrazitelný aktualizační příkaz (stejný, jaký spustí konzole).
    pub command: Option<String>,
    pub note: Option<String>,
}

/// Odpověď `devtool_update_command`.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DevCommand {
    pub argv: Vec<String>,
    pub display: String,
    pub cwd: Option<String>,
    pub note: Option<String>,
    /// Co se tímhle během neaktualizuje a proč („21.0.0 (…): rozbitá…“).
    pub skipped: Vec<String>,
    /// Spouští instalátor (winget, MSI, setup.exe…): najednou smí běžet
    /// jen jeden a ne, když pracuje Windows Installer (`straz`).
    #[serde(skip)]
    instalator: bool,
}

/// Událost `devtool-output`.
#[derive(Debug, Clone, Serialize)]
pub struct OutputEvent {
    pub run_id: u32,
    /// "out" | "err" | "sys" (hlášení WinSentu, ne výstup procesu)
    pub stream: &'static str,
    pub line: String,
    /// Řádek vypadá jako chyba (`vysledek::je_chybovy_radek`) — UI ho
    /// zvýrazní. Ne každý řádek na stderr je chyba (rustup-init, git
    /// a winget tam píšou i průběh).
    pub chyba: bool,
}

/// Událost `devtool-exit`.
#[derive(Debug, Clone, Serialize)]
pub struct ExitEvent {
    pub run_id: u32,
    /// None = proces ukončen zvenku (Zastavit) nebo kód nejde zjistit.
    pub code: Option<i32>,
    /// Podle kódu (ne podle stderr): 0, „žádná použitelná aktualizace“
    /// winget nebo „hotovo, nutný restart“ jsou úspěch.
    pub ok: bool,
    /// Co kód znamená, česky (winget/MSI/VS Installer); None u nuly.
    pub vyznam: Option<String>,
    /// Záznam v historii Dev tools (výstup se dá stáhnout).
    pub historie: Option<u64>,
}

// ───────────────────────────── katalog ─────────────────────────────

/// Jak se nástroj hledá. Většina je „jednoduchá“ (PATH + známá místa +
/// `--version`); zbytek má vlastní zdroje pravdy.
#[derive(Clone, Copy, PartialEq)]
enum Druh {
    Jednoduchy,
    Python,
    Pip,
    Java,
    Rust,
    Dotnet,
    Msvc,
    Wsl,
}

struct Def {
    id: &'static str,
    kat: &'static str,
    nazev: &'static str,
    druh: Druh,
    /// Jména spustitelných souborů bez přípony (PATHEXT doplní .exe/.cmd).
    exe: &'static [&'static str],
    args: &'static [&'static str],
    limit_ms: u64,
    /// Místa, kde nástroj bývá, i když není na PATH.
    znama: fn(&Prostredi) -> Vec<PathBuf>,
    /// Začátky winget ID, podle kterých se řádek `winget list` přiřadí.
    winget: &'static [&'static str],
    /// Jména balíčků Chocolatey, pod kterými nástroj bývá.
    choco: &'static [&'static str],
}

const fn def(
    id: &'static str,
    kat: &'static str,
    nazev: &'static str,
    exe: &'static [&'static str],
    znama: fn(&Prostredi) -> Vec<PathBuf>,
    winget: &'static [&'static str],
    choco: &'static [&'static str],
) -> Def {
    Def {
        id,
        kat,
        nazev,
        druh: Druh::Jednoduchy,
        exe,
        args: &["--version"],
        limit_ms: 3000,
        znama,
        winget,
        choco,
    }
}

const fn zvlastni(id: &'static str, kat: &'static str, nazev: &'static str, druh: Druh) -> Def {
    Def {
        id,
        kat,
        nazev,
        druh,
        exe: &[],
        args: &[],
        limit_ms: 3000,
        znama: nic,
        winget: &[],
        choco: &[],
    }
}

fn nic(_: &Prostredi) -> Vec<PathBuf> {
    Vec::new()
}

/// Pořadí tady = pořadí v UI (kategorie řadí UI samo).
static KATALOG: &[Def] = &[
    // ── správci balíčků ──
    def(
        "winget",
        "pm",
        "winget",
        &["winget"],
        zn_winget,
        &["Microsoft.AppInstaller"],
        &[],
    ),
    Def {
        // Scoop je PowerShell skript: start trvá déle než u exe.
        limit_ms: 8000,
        ..def("scoop", "pm", "Scoop", &["scoop"], zn_scoop, &[], &[])
    },
    Def {
        limit_ms: 6000,
        ..def(
            "choco",
            "pm",
            "Chocolatey",
            &["choco"],
            zn_choco,
            &["Chocolatey.Chocolatey"],
            &["chocolatey"],
        )
    },
    def("npm", "pm", "npm", &["npm"], zn_npm, &[], &[]),
    def(
        "pnpm",
        "pm",
        "pnpm",
        &["pnpm"],
        zn_pnpm,
        &["pnpm.pnpm"],
        &["pnpm"],
    ),
    def(
        "yarn",
        "pm",
        "Yarn",
        &["yarn"],
        zn_yarn,
        &["Yarn.Yarn"],
        &["yarn"],
    ),
    zvlastni("pip", "pm", "pip", Druh::Pip),
    def("pipx", "pm", "pipx", &["pipx"], zn_pipx, &[], &[]),
    def(
        "rustup",
        "pm",
        "rustup",
        &["rustup"],
        zn_rustup,
        &["Rustlang.Rustup"],
        &["rustup.install"],
    ),
    def("cargo", "pm", "Cargo", &["cargo"], zn_cargo, &[], &[]),
    // ── správa verzí ──
    def(
        "git",
        "vcs",
        "Git",
        &["git"],
        zn_git,
        &["Git.Git"],
        &["git", "git.install"],
    ),
    def(
        "gh",
        "vcs",
        "GitHub CLI",
        &["gh"],
        zn_gh,
        &["GitHub.cli"],
        &["gh"],
    ),
    // ── jazyky a běhová prostředí ──
    def(
        "node",
        "lang",
        "Node.js",
        &["node"],
        zn_node,
        &["OpenJS.NodeJS"],
        &["nodejs", "nodejs-lts", "nodejs.install"],
    ),
    Def {
        winget: &["Python.Python."],
        choco: &["python", "python3"],
        ..zvlastni("python", "lang", "Python", Druh::Python)
    },
    Def {
        winget: &[
            "EclipseAdoptium.Temurin.",
            "AdoptOpenJDK.",
            "Microsoft.OpenJDK.",
            "Oracle.JDK.",
            "Oracle.JavaRuntimeEnvironment",
            "Azul.Zulu.",
            "Amazon.Corretto.",
            "BellSoft.Liberica",
            "IBM.Semeru",
        ],
        choco: &["temurin", "openjdk", "jre8", "oraclejdk"],
        ..zvlastni("java", "lang", "Java", Druh::Java)
    },
    zvlastni("rust", "lang", "Rust", Druh::Rust),
    Def {
        winget: &[
            "Microsoft.DotNet.SDK.",
            "Microsoft.DotNet.Runtime.",
            "Microsoft.DotNet.DesktopRuntime.",
            "Microsoft.DotNet.AspNetCore.",
        ],
        ..zvlastni("dotnet", "lang", ".NET", Druh::Dotnet)
    },
    Def {
        args: &["version"],
        ..def(
            "go",
            "lang",
            "Go",
            &["go"],
            zn_go,
            &["GoLang.Go"],
            &["golang"],
        )
    },
    def(
        "bun",
        "lang",
        "Bun",
        &["bun"],
        zn_bun,
        &["Oven-sh.Bun"],
        &["bun"],
    ),
    def(
        "deno",
        "lang",
        "Deno",
        &["deno"],
        zn_deno,
        &["DenoLand.Deno"],
        &["deno"],
    ),
    // ── C/C++ ──
    Def {
        // Ne „Microsoft.VisualStudio.“ samotné: to je i Locator a další doplňky.
        winget: &[
            "Microsoft.VisualStudio.2017.",
            "Microsoft.VisualStudio.2019.",
            "Microsoft.VisualStudio.2022.",
            "Microsoft.VisualStudio.2026.",
        ],
        ..zvlastni("msvc", "cpp", "Visual Studio / MSVC", Druh::Msvc)
    },
    def(
        "llvm",
        "cpp",
        "LLVM / Clang",
        &["clang"],
        zn_llvm,
        &["LLVM.LLVM"],
        &["llvm"],
    ),
    def(
        "mingw",
        "cpp",
        "MinGW (GCC)",
        &["gcc"],
        zn_mingw,
        &["BrechtSanders.WinLibs", "MSYS2.MSYS2"],
        &["mingw"],
    ),
    def(
        "cmake",
        "cpp",
        "CMake",
        &["cmake"],
        zn_cmake,
        &["Kitware.CMake"],
        &["cmake", "cmake.install"],
    ),
    def(
        "ninja",
        "cpp",
        "Ninja",
        &["ninja"],
        nic,
        &["Ninja-build.Ninja"],
        &["ninja"],
    ),
    // ── ostatní ──
    def(
        "docker",
        "ost",
        "Docker",
        &["docker"],
        zn_docker,
        &["Docker.DockerDesktop"],
        &["docker-desktop"],
    ),
    Def {
        winget: &["Microsoft.WSL"],
        ..zvlastni("wsl", "ost", "WSL", Druh::Wsl)
    },
];

/// Kdo patří ke komu: npm k Node.js, pip k Pythonu… (dítě, rodič).
const PRISLUSNOST: &[(&str, &str)] = &[
    ("npm", "node"),
    ("pnpm", "node"),
    ("yarn", "node"),
    ("pip", "python"),
];

// ─────────────────────────── známá místa ───────────────────────────

fn zn_winget(e: &Prostredi) -> Vec<PathBuf> {
    vec![e.localappdata.join(r"Microsoft\WindowsApps\winget.exe")]
}
fn zn_scoop(e: &Prostredi) -> Vec<PathBuf> {
    e.scoop_koreny()
        .iter()
        .map(|k| k.join(r"shims\scoop.cmd"))
        .collect()
}
fn zn_choco(e: &Prostredi) -> Vec<PathBuf> {
    vec![e.choco_koren().join(r"bin\choco.exe")]
}
fn nvm_verze(e: &Prostredi) -> Vec<PathBuf> {
    let Some(home) = e.nvm_home() else {
        return Vec::new();
    };
    let mut v: Vec<PathBuf> = std::fs::read_dir(home)
        .into_iter()
        .flatten()
        .flatten()
        .map(|d| d.path())
        .filter(|p| {
            p.is_dir()
                && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    n.starts_with('v') && n[1..].starts_with(|c: char| c.is_ascii_digit())
                })
        })
        .collect();
    v.sort();
    v
}
fn zn_node(e: &Prostredi) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = nvm_verze(e)
        .into_iter()
        .map(|d| d.join("node.exe"))
        .collect();
    v.push(e.programfiles.join(r"nodejs\node.exe"));
    v
}
fn zn_npm(e: &Prostredi) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = nvm_verze(e)
        .into_iter()
        .map(|d| d.join("npm.cmd"))
        .collect();
    v.push(e.programfiles.join(r"nodejs\npm.cmd"));
    v.push(e.appdata.join(r"npm\npm.cmd"));
    v
}
fn zn_pnpm(e: &Prostredi) -> Vec<PathBuf> {
    vec![
        e.localappdata.join(r"pnpm\pnpm.exe"),
        e.appdata.join(r"npm\pnpm.cmd"),
    ]
}
fn zn_yarn(e: &Prostredi) -> Vec<PathBuf> {
    vec![
        e.appdata.join(r"npm\yarn.cmd"),
        e.programfiles86.join(r"Yarn\bin\yarn.cmd"),
    ]
}
fn zn_pipx(e: &Prostredi) -> Vec<PathBuf> {
    vec![e.profil.join(r".local\bin\pipx.exe")]
}
fn zn_rustup(e: &Prostredi) -> Vec<PathBuf> {
    vec![e.cargo_home().join(r"bin\rustup.exe")]
}
fn zn_cargo(e: &Prostredi) -> Vec<PathBuf> {
    vec![e.cargo_home().join(r"bin\cargo.exe")]
}
fn zn_git(e: &Prostredi) -> Vec<PathBuf> {
    vec![
        e.programfiles.join(r"Git\cmd\git.exe"),
        e.localappdata.join(r"Programs\Git\cmd\git.exe"),
    ]
}
fn zn_gh(e: &Prostredi) -> Vec<PathBuf> {
    vec![e.programfiles.join(r"GitHub CLI\gh.exe")]
}
fn zn_go(e: &Prostredi) -> Vec<PathBuf> {
    vec![e.programfiles.join(r"Go\bin\go.exe")]
}
fn zn_bun(e: &Prostredi) -> Vec<PathBuf> {
    vec![e.profil.join(r".bun\bin\bun.exe")]
}
fn zn_deno(e: &Prostredi) -> Vec<PathBuf> {
    vec![e.profil.join(r".deno\bin\deno.exe")]
}
fn zn_llvm(e: &Prostredi) -> Vec<PathBuf> {
    vec![e.programfiles.join(r"LLVM\bin\clang.exe")]
}
fn zn_mingw(_: &Prostredi) -> Vec<PathBuf> {
    [
        r"C:\msys64\ucrt64\bin\gcc.exe",
        r"C:\msys64\mingw64\bin\gcc.exe",
        r"C:\MinGW\bin\gcc.exe",
    ]
    .iter()
    .map(PathBuf::from)
    .collect()
}
fn zn_cmake(e: &Prostredi) -> Vec<PathBuf> {
    vec![e.programfiles.join(r"CMake\bin\cmake.exe")]
}
fn zn_docker(e: &Prostredi) -> Vec<PathBuf> {
    vec![e
        .programfiles
        .join(r"Docker\Docker\resources\bin\docker.exe")]
}

// ──────────────────────────── prostředí ────────────────────────────

const KLIC_SYS_ENV: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";

struct Promenna {
    nazev: String,
    hodnota: String,
    uzivatel: bool,
}

/// Prostředí tak, jak ho uvidí NOVĚ otevřený terminál.
///
/// Proměnné procesu UI jsou z chvíle jeho startu — kdo mezitím nainstaloval
/// Python nebo nastavil JAVA_HOME, by tu změnu neviděl, dokud by se
/// neodhlásil. Proto se PATH i trvalé proměnné čtou z registru (systém,
/// pak uživatel — stejné pořadí, jaké skládá Windows) a rozbalují se tady.
struct Prostredi {
    promenne: Vec<Promenna>,
    path: Vec<PathBuf>,
    path_text: String,
    pathext: Vec<String>,
    /// Jména souborů (malými písmeny) v každé složce PATH. Jedno čtení
    /// složky místo tisíců dotazů „existuje X?“.
    obsah: Vec<HashSet<String>>,
    profil: PathBuf,
    appdata: PathBuf,
    localappdata: PathBuf,
    programfiles: PathBuf,
    programfiles86: PathBuf,
    programdata: PathBuf,
    systemroot: PathBuf,
}

/// Proměnné, které Windows při přihlášení nastaví podle uživatele
/// a relace — přednost před hodnotou v registru (viz `z_hodnot`).
fn je_relacni(n: &str) -> bool {
    const RELACNI: &[&str] = &[
        "USERNAME",
        "USERDOMAIN",
        "USERDOMAIN_ROAMINGPROFILE",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "HOMEDRIVE",
        "HOMEPATH",
        "HOMESHARE",
        "LOGONSERVER",
        "SESSIONNAME",
        "CLIENTNAME",
    ];
    RELACNI.iter().any(|r| r.eq_ignore_ascii_case(n))
}

fn proc_env(n: &str) -> PathBuf {
    std::env::var_os(n).map(PathBuf::from).unwrap_or_default()
}

/// Rozbalí `%JMENO%`. Neznámé jméno zůstane, jak je (jako v cmd).
fn rozbal(text: &str, hledej: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = text.to_string();
    // Víc kol kvůli vnořeným odkazům (Path → %NVM_HOME% → %APPDATA%…).
    for _ in 0..4 {
        if !out.contains('%') {
            break;
        }
        let mut dalsi = String::with_capacity(out.len());
        let mut zbytek = out.as_str();
        let mut zmena = false;
        while let Some(a) = zbytek.find('%') {
            dalsi.push_str(&zbytek[..a]);
            let po = &zbytek[a + 1..];
            match po.find('%') {
                Some(b) if b > 0 => {
                    let nazev = &po[..b];
                    match hledej(nazev) {
                        Some(h) => {
                            dalsi.push_str(&h);
                            zmena = true;
                        }
                        None => {
                            dalsi.push('%');
                            dalsi.push_str(nazev);
                            dalsi.push('%');
                        }
                    }
                    zbytek = &po[b + 1..];
                }
                _ => {
                    dalsi.push('%');
                    zbytek = po;
                }
            }
        }
        dalsi.push_str(zbytek);
        out = dalsi;
        if !zmena {
            break;
        }
    }
    out
}

impl Prostredi {
    fn nacti() -> Self {
        let sys = registry::enum_values(HKEY_LOCAL_MACHINE, KLIC_SYS_ENV);
        let usr = registry::enum_values(HKEY_CURRENT_USER, "Environment");
        Self::z_hodnot(sys, usr)
    }

    fn z_hodnot(sys: Vec<(String, String)>, usr: Vec<(String, String)>) -> Self {
        // Proměnné přihlášení skládá Windows samo a registr je nemá (nebo
        // má špatně — systémový klíč obsahuje USERNAME=SYSTEM). Ty se
        // berou z procesu, nikdy z registru.
        let sys: Vec<_> = sys.into_iter().filter(|(k, _)| !je_relacni(k)).collect();
        let usr: Vec<_> = usr.into_iter().filter(|(k, _)| !je_relacni(k)).collect();
        let hledej = |n: &str| -> Option<String> {
            usr.iter()
                .chain(sys.iter())
                .find(|(k, _)| k.eq_ignore_ascii_case(n) && !k.eq_ignore_ascii_case("path"))
                .map(|(_, v)| v.clone())
                .or_else(|| std::env::var(n).ok())
        };
        let ziskej = |seznam: &[(String, String)], n: &str| {
            seznam
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(n))
                .map(|(_, v)| rozbal(v, &hledej))
                .unwrap_or_default()
        };
        let sys_path = ziskej(&sys, "Path");
        let usr_path = ziskej(&usr, "Path");
        let path_text = match (sys_path.is_empty(), usr_path.is_empty()) {
            (false, false) => format!("{sys_path};{usr_path}"),
            (false, true) => sys_path,
            (true, false) => usr_path,
            // Registr nečitelný: aspoň to, co má proces.
            (true, true) => std::env::var("PATH").unwrap_or_default(),
        };
        let pathext_text = {
            let p = ziskej(&sys, "PATHEXT");
            if p.is_empty() {
                ".COM;.EXE;.BAT;.CMD".to_string()
            } else {
                p
            }
        };
        // Jen to, co jde spustit přímo; .VBS/.JS/.MSC by spouštěl jiný hostitel.
        let pathext: Vec<String> = pathext_text
            .split(';')
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| matches!(s.as_str(), ".com" | ".exe" | ".bat" | ".cmd"))
            .collect();

        let mut promenne = Vec::new();
        for (seznam, uzivatel) in [(&sys, false), (&usr, true)] {
            for (n, v) in seznam.iter() {
                if n.eq_ignore_ascii_case("path") {
                    continue;
                }
                promenne.push(Promenna {
                    nazev: n.clone(),
                    hodnota: rozbal(v, &hledej),
                    uzivatel,
                });
            }
        }

        let path: Vec<PathBuf> = path_text
            .split(';')
            .map(|s| s.trim().trim_matches('"'))
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .collect();
        // Síťové složky (\\server\…) se nečtou: nedostupný server umí
        // read_dir držet desítky sekund a detekce by visela.
        let mut cache: HashMap<String, usize> = HashMap::new();
        let mut obsahy: Vec<HashSet<String>> = Vec::new();
        let mut obsah = Vec::with_capacity(path.len());
        for d in &path {
            let k = norm(d);
            let i = *cache.entry(k.clone()).or_insert_with(|| {
                let set: HashSet<String> = if k.starts_with(r"\\") {
                    HashSet::new()
                } else {
                    std::fs::read_dir(d)
                        .into_iter()
                        .flatten()
                        .flatten()
                        .filter_map(|e| e.file_name().to_str().map(|s| s.to_lowercase()))
                        .collect()
                };
                obsahy.push(set);
                obsahy.len() - 1
            });
            obsah.push(i);
        }
        let obsah = obsah.into_iter().map(|i| obsahy[i].clone()).collect();

        Prostredi {
            promenne,
            path,
            path_text,
            pathext,
            obsah,
            profil: proc_env("USERPROFILE"),
            appdata: proc_env("APPDATA"),
            localappdata: proc_env("LOCALAPPDATA"),
            programfiles: proc_env("ProgramFiles"),
            programfiles86: proc_env("ProgramFiles(x86)"),
            programdata: proc_env("ProgramData"),
            systemroot: proc_env("SystemRoot"),
        }
    }

    /// Hodnota proměnné: trvalá uživatelská, trvalá systémová, pak procesu.
    fn prom(&self, n: &str) -> Option<String> {
        let z = |uz: bool| {
            self.promenne
                .iter()
                .find(|p| p.uzivatel == uz && p.nazev.eq_ignore_ascii_case(n))
                .map(|p| p.hodnota.clone())
        };
        z(true)
            .or_else(|| z(false))
            .or_else(|| std::env::var(n).ok())
            .filter(|s| !s.trim().is_empty())
    }

    /// Všechny výskyty `jmeno` na PATH v pořadí, v jakém je projde
    /// terminál: složka po složce, v každé podle PATHEXT.
    fn najdi(&self, jmeno: &str) -> Vec<(PathBuf, usize)> {
        let mut out = Vec::new();
        for (i, d) in self.path.iter().enumerate() {
            for ext in &self.pathext {
                let f = format!("{jmeno}{ext}").to_lowercase();
                if self.obsah[i].contains(&f) {
                    out.push((d.join(format!("{jmeno}{ext}")), i));
                    // Terminál vezme v jedné složce jen první příponu.
                    break;
                }
            }
        }
        out
    }

    fn cargo_home(&self) -> PathBuf {
        self.prom("CARGO_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| self.profil.join(".cargo"))
    }
    fn rustup_home(&self) -> PathBuf {
        self.prom("RUSTUP_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| self.profil.join(".rustup"))
    }
    fn nvm_home(&self) -> Option<PathBuf> {
        self.prom("NVM_HOME").map(PathBuf::from)
    }
    fn scoop_koreny(&self) -> Vec<PathBuf> {
        let mut v = vec![self
            .prom("SCOOP")
            .map(PathBuf::from)
            .unwrap_or_else(|| self.profil.join("scoop"))];
        v.push(
            self.prom("SCOOP_GLOBAL")
                .map(PathBuf::from)
                .unwrap_or_else(|| self.programdata.join("scoop")),
        );
        v
    }
    fn choco_koren(&self) -> PathBuf {
        self.prom("ChocolateyInstall")
            .map(PathBuf::from)
            .unwrap_or_else(|| self.programdata.join("chocolatey"))
    }

    /// Prostředí pro spouštěný proces: proměnné procesu + čerstvý PATH
    /// a trvalé proměnné z registru (co by měl nový terminál).
    fn aplikuj(&self, cmd: &mut Command) {
        for p in &self.promenne {
            cmd.env(&p.nazev, &p.hodnota);
        }
        cmd.env("PATH", &self.path_text);
    }
}

// ─────────────────────────── cesty, hashe ───────────────────────────

/// Normalizovaná cesta pro porovnávání: malá písmena, zpětná lomítka,
/// bez koncového lomítka.
fn norm(p: &Path) -> String {
    let s = p.to_string_lossy().replace('/', "\\").to_lowercase();
    let s = s.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(s);
    s.trim_end_matches('\\').to_string()
}

/// Je `p` rovno `koren` nebo uvnitř něj?
fn pod(p: &str, koren: &str) -> bool {
    !koren.is_empty()
        && (p == koren || (p.starts_with(koren) && p[koren.len()..].starts_with('\\')))
}

/// Skutečná cesta (symlinky NVM_SYMLINK/javapath rozbalené). Zástupce
/// aplikací z WindowsApps se rozbalit nedá — ten zůstane, jak je.
fn kanon(p: &Path) -> PathBuf {
    match std::fs::canonicalize(p) {
        Ok(c) => {
            let s = c.to_string_lossy();
            if let Some(r) = s.strip_prefix(r"\\?\UNC\") {
                PathBuf::from(format!(r"\\{r}"))
            } else if let Some(r) = s.strip_prefix(r"\\?\") {
                PathBuf::from(r)
            } else {
                c
            }
        }
        Err(_) => p.to_path_buf(),
    }
}

/// Kořen instalace k spustitelnému souboru: `…\Git\cmd\git.exe` → `…\Git`.
fn koren(exe: &Path) -> PathBuf {
    let Some(dir) = exe.parent() else {
        return exe.to_path_buf();
    };
    let jm = dir
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if matches!(jm.as_str(), "bin" | "cmd" | "scripts" | "sbin") {
        dir.parent().unwrap_or(dir).to_path_buf()
    } else {
        dir.to_path_buf()
    }
}

/// FNV-1a: krátký stabilní klíč instalace z cesty (bez závislosti).
fn hash(s: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn zobraz_cestu(p: &Path) -> String {
    p.to_string_lossy().to_string()
}

/// ID balíčku / jméno aplikace z detekce nebo z výstupu správce.
/// Do příkazové řádky smí jen to, co projde: `^[A-Za-z0-9][A-Za-z0-9._+-]*$`.
/// První znak alfanumerický, aby „ID“ nemohlo být přepínačem (`--override`).
fn platne_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
}

/// Verze, která smí do příkazu (`npm@10.9.2`): jen čísla a tečky.
fn cista_verze(s: &str) -> bool {
    s.len() <= 32
        && s.split('.').count() >= 2
        && s.split('.')
            .all(|c| !c.is_empty() && c.chars().all(|ch| ch.is_ascii_digit()))
}

// ───────────────────────────── verze ─────────────────────────────

/// První verze v textu `--version`: „git version 2.47.1.windows.1“,
/// „v22.12.0“, „go version go1.23.4 windows/amd64“, `java version "21.0.2"`.
fn najdi_verzi(text: &str) -> Option<String> {
    for slovo in text.split(|c: char| {
        c.is_whitespace() || matches!(c, '(' | ')' | ',' | '"' | '\'' | '[' | ']' | ';' | '=')
    }) {
        let s = slovo.trim_end_matches([':', '.', '-']);
        let s = s
            .strip_prefix('v')
            .or_else(|| s.strip_prefix("go"))
            .unwrap_or(s);
        if s.starts_with(|c: char| c.is_ascii_digit())
            && s.contains('.')
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+'))
        {
            return Some(s.to_string());
        }
    }
    None
}

/// Číselné složky verze pro porovnání. „2.47.1.windows.1“ → [2,47,1,1],
/// „1.85.0-nightly“ → [1,85,0], staré Javy „1.8.0_503“ → [8,0,503].
fn cisla(v: &str) -> Vec<u64> {
    let v = v.split_whitespace().next().unwrap_or("");
    let v = v.trim_start_matches(['v', 'V']);
    let java = v.contains('_');
    let v = v.split(['-', '+']).next().unwrap_or(v);
    let mut c: Vec<u64> = v
        .split(|ch: char| !ch.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse().ok())
        .collect();
    if java && c.len() >= 2 && c[0] == 1 && (2..=8).contains(&c[1]) {
        c.remove(0);
    }
    c
}

fn porovnej(a: &str, b: &str) -> std::cmp::Ordering {
    let (a, b) = (cisla(a), cisla(b));
    let n = a.len().max(b.len());
    for i in 0..n {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x.cmp(&y);
        }
    }
    std::cmp::Ordering::Equal
}

/// Patří dvě verze ke stejné instalaci? Shoda v prvních (až) třech
/// číslech: winget „17.0.8.7“ ↔ Java „17.0.8“, „2.34.1“ ↔ „2.34.1.windows.1“.
fn verze_sedi(a: &str, b: &str) -> bool {
    let (a, b) = (cisla(a), cisla(b));
    let n = a.len().min(b.len()).min(3);
    n >= 2 && a[..n] == b[..n]
}

fn hlavni(v: &str) -> Option<u64> {
    cisla(v).first().copied()
}

type Trojice = (u64, u64, u64);

fn trojice(v: &str) -> Trojice {
    let c = cisla(v);
    let g = |i: usize| c.get(i).copied().unwrap_or(0);
    (g(0), g(1), g(2))
}

/// Splňuje verze rozsah `engines.node` z npm („^20.17.0 || >=22.9.0“,
/// „>=18“, „14.x“)? None = zápis, kterému nerozumím — pak se nehádá.
fn splnuje_semver(verze: &str, rozsah: &str) -> Option<bool> {
    let v = trojice(verze);
    // Část verze v rozsahu: čísla a zástupné x/*; kolik čísel je zadaných.
    fn cast(t: &str) -> Option<(Trojice, usize)> {
        let t = t.trim_start_matches(['v', '=']);
        if t.is_empty() || t == "*" || t.eq_ignore_ascii_case("x") {
            return Some(((0, 0, 0), 0));
        }
        let mut c = Vec::new();
        for k in t.split('.') {
            if k == "*" || k.eq_ignore_ascii_case("x") {
                break;
            }
            // Předběžné verze („-rc.1“) v enginech skoro nejsou; radši nevím.
            c.push(k.parse::<u64>().ok()?);
        }
        if c.len() > 3 {
            return None;
        }
        let g = |i: usize| c.get(i).copied().unwrap_or(0);
        Some(((g(0), g(1), g(2)), c.len()))
    }
    // Horní mez (výlučně) pro částečnou verzi: 14 → 15.0.0, 14.2 → 14.3.0.
    let dalsi = |(a, b, _): Trojice, n: usize| match n {
        0 => (u64::MAX, 0, 0),
        1 => (a + 1, 0, 0),
        2 => (a, b + 1, 0),
        _ => (u64::MAX, 0, 0),
    };
    let srovnani = |t: &str| -> Option<bool> {
        let (op, zbytek) = [">=", "<=", ">", "<", "^", "~", "="]
            .iter()
            .find_map(|op| t.strip_prefix(op).map(|z| (*op, z)))
            .unwrap_or(("", t));
        let (z, n) = cast(zbytek)?;
        Some(match op {
            ">=" => v >= z,
            ">" if n < 3 => v >= dalsi(z, n),
            ">" => v > z,
            "<" => v < z,
            "<=" if n < 3 => v < dalsi(z, n),
            "<=" => v <= z,
            "^" => {
                let horni = match (z, n) {
                    (_, 0) => (u64::MAX, 0, 0),
                    ((a, _, _), _) if a > 0 => (a + 1, 0, 0),
                    ((0, b, _), 2..) if b > 0 => (0, b + 1, 0),
                    ((0, 0, c), 3) => (0, 0, c + 1),
                    _ => dalsi(z, n),
                };
                v >= z && v < horni
            }
            "~" if n == 0 => true,
            "~" => v >= z && v < dalsi(z, n.min(2)),
            _ if n < 3 => v >= z && v < dalsi(z, n),
            _ => v == z,
        })
    };
    let mut nejaka = false;
    for alt in rozsah.split("||") {
        // „>= 18“ s mezerou: operátor patří k následujícímu číslu.
        let mut t: Vec<String> = Vec::new();
        let mut op = String::new();
        for k in alt.split_whitespace() {
            // „1.2 - 2.3“ (rozpětí) by šlo, ale v enginech se nevyskytuje.
            if k == "-" {
                return None;
            }
            if k.chars().all(|c| matches!(c, '>' | '<' | '=' | '^' | '~')) {
                op.push_str(k);
            } else {
                t.push(format!("{op}{k}"));
                op.clear();
            }
        }
        if !op.is_empty() {
            return None;
        }
        let mut vse = true;
        for k in &t {
            vse &= srovnani(k)?;
        }
        nejaka |= vse;
    }
    Some(nejaka)
}

/// Splňuje verze Pythonu `requires_python` z PyPI („>=3.9“,
/// „>=2.7,!=3.0.*,!=3.1.*“)? None = zápis, kterému nerozumím.
fn splnuje_pep440(verze: &str, rozsah: &str) -> Option<bool> {
    let v = cisla(verze);
    let cmp = |b: &[u64]| {
        let n = v.len().max(b.len());
        (0..n)
            .map(|i| {
                v.get(i)
                    .copied()
                    .unwrap_or(0)
                    .cmp(&b.get(i).copied().unwrap_or(0))
            })
            .find(|o| o.is_ne())
            .unwrap_or(std::cmp::Ordering::Equal)
    };
    let cisla_presne = |t: &str| -> Option<Vec<u64>> {
        t.split('.').map(|k| k.trim().parse::<u64>().ok()).collect()
    };
    let mut ok = true;
    for k in rozsah.split(',').map(str::trim).filter(|k| !k.is_empty()) {
        let (op, z) = ["===", "~=", "==", "!=", ">=", "<=", ">", "<"]
            .iter()
            .find_map(|op| k.strip_prefix(op).map(|z| (*op, z.trim())))?;
        let splneno = if let Some(pre) = z.strip_suffix(".*") {
            let p = cisla_presne(pre)?;
            let sedi = v.len() >= p.len() && v[..p.len()] == p[..];
            match op {
                "==" => sedi,
                "!=" => !sedi,
                _ => return None,
            }
        } else {
            let b = cisla_presne(z)?;
            use std::cmp::Ordering::*;
            match op {
                "==" | "===" => cmp(&b) == Equal,
                "!=" => cmp(&b) != Equal,
                ">=" => cmp(&b) != Less,
                "<=" => cmp(&b) != Greater,
                ">" => cmp(&b) == Greater,
                "<" => cmp(&b) == Less,
                // ~=3.8 → >=3.8, ==3.*; ~=3.8.1 → >=3.8.1, ==3.8.*
                "~=" if b.len() >= 2 => {
                    let pre = &b[..b.len() - 1];
                    cmp(&b) != Less && v.len() >= pre.len() && v[..pre.len()] == pre[..]
                }
                _ => return None,
            }
        };
        ok &= splneno;
    }
    Some(ok)
}

// ──────────────────────────── procesy ────────────────────────────

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Job object: zastavit = zabít celý strom (npm.cmd → cmd → node →…),
/// ne jen přímého potomka.
struct Job(windows::Win32::Foundation::HANDLE);

// SAFETY: handle jobu je jen číslo jádra; volání nad ním jsou thread-safe.
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

impl Job {
    fn nova() -> Option<Job> {
        use windows::Win32::System::JobObjects::CreateJobObjectW;
        // SAFETY: bez atributů a bez jména; handle zavře Drop.
        unsafe {
            CreateJobObjectW(None, windows::core::PCWSTR::null())
                .ok()
                .map(Job)
        }
    }
    fn pridej(&self, child: &Child) -> bool {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::System::JobObjects::AssignProcessToJobObject;
        // SAFETY: handle procesu patří živému `Child`.
        unsafe {
            AssignProcessToJobObject(
                self.0,
                windows::Win32::Foundation::HANDLE(child.as_raw_handle()),
            )
            .is_ok()
        }
    }
    /// Job konzole: s posledním handle (konec WinSentu) zabije všechno,
    /// co v něm ještě běží. Potomci by po konci WinSentu stejně spolehlivě
    /// nedoběhli — drží jeho roury, otázka [Y/n] dostane EOF, další zápis
    /// EPIPE — a běželi by bez okna, nikým nesledovaní. Zabití je aspoň
    /// předvídatelné. BREAKAWAY_OK: instalátor, který si o vystoupení
    /// z jobu řekne (CREATE_BREAKAWAY_FROM_JOB), by se bez něj nespustil.
    fn nova_konzole() -> Option<Job> {
        use windows::Win32::System::JobObjects::{
            JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_BREAKAWAY_OK,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };
        let j = Job::nova()?;
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
        // SAFETY: platný handle jobu, struktura i délka odpovídají třídě.
        unsafe {
            SetInformationJobObject(
                j.0,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const core::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
            .ok()?;
        }
        Some(j)
    }
    /// Vypne KILL_ON_JOB_CLOSE: co v jobu ještě běží (démon, okno, které
    /// příkaz pustil a nechal), zavření jobu přežije.
    fn pust(&self) {
        use windows::Win32::System::JobObjects::{
            JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_BREAKAWAY_OK,
        };
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_BREAKAWAY_OK;
        // SAFETY: platný handle jobu, struktura i délka odpovídají třídě.
        unsafe {
            let _ = SetInformationJobObject(
                self.0,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const core::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
        }
    }
    /// Kolik procesů v jobu ještě běží (None = nejde zjistit).
    fn aktivnich(&self) -> Option<u32> {
        use windows::Win32::System::JobObjects::{
            JobObjectBasicAccountingInformation, QueryInformationJobObject,
            JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
        };
        let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // SAFETY: platný handle jobu, výstupní struktura odpovídá třídě.
        unsafe {
            QueryInformationJobObject(
                Some(self.0),
                JobObjectBasicAccountingInformation,
                &mut info as *mut _ as *mut core::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                None,
            )
            .ok()?;
        }
        Some(info.ActiveProcesses)
    }
    fn ukonci(&self) {
        use windows::Win32::System::JobObjects::TerminateJobObject;
        // SAFETY: platný handle jobu.
        unsafe {
            let _ = TerminateJobObject(self.0, 1);
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // Sondy: job bez KILL_ON_JOB_CLOSE, zavření nic nezabíjí (sonda už
        // doběhla, nebo ji `spust` zabil sám). Konzole: viz `nova_konzole`.
        // SAFETY: handle z CreateJobObjectW, zavírá se jednou.
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

/// Proměnné jen pro sondy a kontroly — ať `--version` nikdy nic nestahuje
/// ani neinstaluje.
const SONDA_ENV: &[(&str, &str)] = &[
    // Proxy rustupu by jinak doinstaloval toolchain z rust-toolchain.toml.
    ("RUSTUP_AUTO_INSTALL", "0"),
    // Shim corepacku by stáhl pnpm/yarn.
    ("COREPACK_ENABLE_NETWORK", "0"),
    ("COREPACK_ENABLE_DOWNLOAD_PROMPT", "0"),
    // go by podle go.mod stáhl jiný toolchain.
    ("GOTOOLCHAIN", "local"),
    ("DOTNET_CLI_TELEMETRY_OPTOUT", "1"),
    ("DOTNET_NOLOGO", "1"),
    ("npm_config_update_notifier", "false"),
    ("NO_COLOR", "1"),
    ("PYTHONIOENCODING", "utf-8"),
];

/// Proměnné pro konzoli: jen to, co zlepší čitelnost výstupu.
const KONZOLE_ENV: &[(&str, &str)] = &[
    ("NO_COLOR", "1"),
    ("PYTHONIOENCODING", "utf-8"),
    ("DOTNET_NOLOGO", "1"),
];

#[derive(Debug, Default, Clone)]
struct Vystup {
    out: String,
    err: String,
    kod: Option<i32>,
}

impl Vystup {
    fn vse(&self) -> String {
        format!("{}\n{}", self.out, self.err)
    }
}

/// Výstup procesu: UTF-8, nebo UTF-16LE (wsl.exe píše UTF-16).
fn dekoduj(b: &[u8]) -> String {
    let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b);
    let nul = b.iter().skip(1).step_by(2).filter(|&&x| x == 0).count();
    if b.starts_with(&[0xFF, 0xFE]) || (b.len() >= 4 && nul * 3 > b.len() / 2) {
        let b = b.strip_prefix(&[0xFF, 0xFE]).unwrap_or(b);
        let u: Vec<u16> = b
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&u);
    }
    String::from_utf8_lossy(b).into_owned()
}

/// Bezpečná pracovní složka sond: System32 nemá rust-toolchain.toml,
/// go.mod, package.json ani podstrčený `pip.py` (python -m bere cwd).
fn slozka_sond(env: &Prostredi) -> PathBuf {
    env.systemroot.join("System32")
}

/// Spustí program bez okna a počká nejvýš `limit`. None = nespustil se
/// nebo nestihl doběhnout (pak se zabije i se všemi potomky).
fn spust(exe: &Path, args: &[&str], limit: Duration, env: &Prostredi) -> Option<Vystup> {
    spust_syrove(exe, args, limit, env, &[]).map(|s| Vystup {
        out: dekoduj(&s.out),
        err: dekoduj(&s.err),
        kod: s.kod,
    })
}

/// Výstup procesu tak, jak přišel (bajty). Pro git s `-z`: oddělovače
/// NUL by heuristika v `dekoduj` (nuly na lichých pozicích = UTF-16)
/// u krátkých výpisů spletla s UTF-16 a z cest by byl nesmysl.
#[derive(Debug, Default, Clone)]
struct SyrovyVystup {
    out: Vec<u8>,
    err: Vec<u8>,
    kod: Option<i32>,
}

/// Jako `spust`, jen s proměnnými navíc (`GIT_OPTIONAL_LOCKS=0`…)
/// a bez dekódování. Pracovní složka je vždy `slozka_sond` — kam má
/// příkaz sahat, mu říkají argumenty (`git -C <kořen>`), ne cwd.
fn spust_syrove(
    exe: &Path,
    args: &[&str],
    limit: Duration,
    env: &Prostredi,
    navic: &[(&str, &str)],
) -> Option<SyrovyVystup> {
    use std::os::windows::process::CommandExt;
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .current_dir(slozka_sond(env))
        .creation_flags(CREATE_NO_WINDOW);
    env.aplikuj(&mut cmd);
    for (k, v) in SONDA_ENV.iter().chain(navic) {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().ok()?;
    let job = Job::nova();
    if let Some(j) = &job {
        j.pridej(&child);
    }
    let cti = |r: Option<Box<dyn Read + Send>>| {
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        if let Some(r) = r {
            std::thread::spawn(move || {
                let mut b = Vec::new();
                // Strop: sonda, která chrlí megabajty, je porucha.
                let _ = r.take(8 << 20).read_to_end(&mut b);
                let _ = tx.send(b);
            });
        }
        rx
    };
    let rx_out = cti(child
        .stdout
        .take()
        .map(|s| Box::new(s) as Box<dyn Read + Send>));
    let rx_err = cti(child
        .stderr
        .take()
        .map(|s| Box::new(s) as Box<dyn Read + Send>));
    let start = Instant::now();
    let kod = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s.code()),
            Ok(None) => {}
            Err(_) => break None,
        }
        if start.elapsed() > limit {
            if let Some(j) = &job {
                j.ukonci();
            }
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(15));
    };
    // Sonda nesmí nic nechat běžet (démon, který si vzal rouru, by navíc
    // držel čtení výstupu do nekonečna).
    if let Some(j) = &job {
        j.ukonci();
    }
    let kod = kod?;
    let out = rx_out
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_default();
    let err = rx_err
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_default();
    Some(SyrovyVystup { out, err, kod })
}

/// Práce rozdělená mezi `vlaken` vláken; výsledky v původním pořadí.
fn paralelne<T: Send, R: Send>(ulohy: Vec<T>, vlaken: usize, f: impl Fn(T) -> R + Sync) -> Vec<R> {
    let n = ulohy.len();
    let fronta = Mutex::new(ulohy.into_iter().enumerate().collect::<Vec<_>>());
    let vysledky: Mutex<Vec<Option<R>>> = Mutex::new((0..n).map(|_| None).collect());
    std::thread::scope(|s| {
        for _ in 0..vlaken.min(n) {
            s.spawn(|| loop {
                let dalsi = fronta.lock().unwrap_or_else(|e| e.into_inner()).pop();
                let Some((i, u)) = dalsi else { break };
                let r = f(u);
                vysledky.lock().unwrap_or_else(|e| e.into_inner())[i] = Some(r);
            });
        }
    });
    vysledky
        .into_inner()
        .unwrap_or_else(|e| e.into_inner())
        .into_iter()
        .flatten()
        .collect()
}

/// Kolik sond naráz. Víc by na slabším stroji jen přetahovalo disk
/// (každá Java/Python je studený start).
const VLAKEN: usize = 6;

/// HTTPS GET s limitem. WinHttp v win-sys timeout nemá (výchozí jsou
/// desítky sekund), takže se čeká ve vlákně a po limitu se odejde;
/// vlákno dojede samo.
fn http_get(host: &str, path: &str, limit: Duration) -> Result<Vec<u8>, String> {
    let (tx, rx) = mpsc::channel();
    let (h, p) = (host.to_string(), path.to_string());
    std::thread::spawn(move || {
        let _ = tx.send(win_sys::http::get(&h, &p, |_| {}).map_err(|e| e.to_string()));
    });
    rx.recv_timeout(limit)
        .unwrap_or_else(|_| Err(format!("{host} neodpověděl včas")))
}

// ──────────────────────────── detekce ────────────────────────────

/// Jak zjistit verzi, když ji neznáme ze souboru.
#[derive(Clone)]
struct Sonda {
    exe: PathBuf,
    args: Vec<&'static str>,
    limit_ms: u64,
    cti: fn(&Vystup) -> Option<String>,
}

fn cti_verzi(v: &Vystup) -> Option<String> {
    najdi_verzi(&v.out).or_else(|| najdi_verzi(&v.err))
}

/// Jeden nález před sondou verze.
struct Nalez {
    tool: &'static str,
    exe: Option<PathBuf>,
    path: PathBuf,
    root: PathBuf,
    verze: Option<String>,
    sonda: Option<Sonda>,
    /// Indexy složek PATH, kde se našel (pořadí = priorita).
    na_path: Vec<usize>,
    zdroj: Option<String>,
    pouziti: Vec<String>,
    klic: Option<String>,
    /// Přebije odvození z PATH (výchozí toolchain rustupu).
    aktivni: Option<bool>,
}

impl Nalez {
    fn novy(tool: &'static str, exe: Option<PathBuf>, path: PathBuf, root: PathBuf) -> Self {
        Nalez {
            tool,
            exe,
            path,
            root,
            verze: None,
            sonda: None,
            na_path: Vec::new(),
            zdroj: None,
            pouziti: Vec::new(),
            klic: None,
            aktivni: None,
        }
    }
}

/// Shim scoopu (`shims\git.exe` + `git.shim` s `path = "…"`) → skutečný soubor.
fn rozbal_shim(p: &Path) -> PathBuf {
    let je_shims = p
        .parent()
        .and_then(|d| d.file_name())
        .is_some_and(|n| n.eq_ignore_ascii_case("shims"));
    if !je_shims {
        return p.to_path_buf();
    }
    let shim = p.with_extension("shim");
    if let Ok(t) = std::fs::read_to_string(&shim) {
        for r in t.lines() {
            if let Some(v) = r.trim().strip_prefix("path") {
                let v = v
                    .trim_start()
                    .trim_start_matches('=')
                    .trim()
                    .trim_matches('"');
                if !v.is_empty() && Path::new(v).is_file() {
                    return PathBuf::from(v);
                }
            }
        }
    }
    p.to_path_buf()
}

/// Verze z `node_modules\<balík>\package.json` vedle shimu — bez
/// spouštění node (npm --version stojí ~300 ms studeného startu).
fn verze_balicku(slozka: &Path, balik: &str) -> Option<String> {
    let t = std::fs::read_to_string(slozka.join("node_modules").join(balik).join("package.json"))
        .ok()?;
    let v: serde_json::Value = serde_json::from_str(&t).ok()?;
    v.get("version")?.as_str().map(str::to_string)
}

fn najdi_jednoduchy(env: &Prostredi, d: &Def) -> Vec<Nalez> {
    let mut out: Vec<Nalez> = Vec::new();
    let mut kandidati: Vec<(PathBuf, Option<usize>)> = Vec::new();
    for jm in d.exe {
        kandidati.extend(env.najdi(jm).into_iter().map(|(p, i)| (p, Some(i))));
    }
    kandidati.extend(
        (d.znama)(env)
            .into_iter()
            .filter(|p| p.is_file())
            .map(|p| (p, None)),
    );

    for (p, idx) in kandidati {
        let skutecny = kanon(&rozbal_shim(&p));
        let k = norm(&skutecny);
        if let Some(n) = out.iter_mut().find(|n| norm(&n.path) == k) {
            if let Some(i) = idx {
                if !n.na_path.contains(&i) {
                    n.na_path.push(i);
                }
            }
            continue;
        }
        let mut n = Nalez::novy(
            d.id,
            Some(skutecny.clone()),
            skutecny.clone(),
            koren(&skutecny),
        );
        n.na_path.extend(idx);
        let dir = skutecny.parent().unwrap_or(Path::new("")).to_path_buf();
        n.verze = match d.id {
            "npm" | "pnpm" | "yarn" => verze_balicku(&dir, d.id),
            _ => None,
        };
        if n.verze.is_none() {
            n.sonda = Some(Sonda {
                exe: skutecny,
                args: d.args.to_vec(),
                limit_ms: d.limit_ms,
                cti: cti_verzi,
            });
        }
        if d.id == "cargo" && pod(&k, &norm(&env.cargo_home())) {
            n.pouziti
                .push("Proxy rustupu — spouští cargo výchozího toolchainu".into());
        }
        out.push(n);
    }
    out
}

/// Je ve WindowsApps opravdový Python ze Storu, nebo jen zástupce,
/// který otevře Microsoft Store? Zástupce se NESMÍ spustit — sonda verze
/// by uživateli na ploše otevřela Store.
fn store_python(env: &Prostredi) -> bool {
    std::fs::read_dir(env.localappdata.join(r"Microsoft\WindowsApps"))
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("PythonSoftwareFoundation.Python.")
        })
}

fn najdi_python(env: &Prostredi) -> Vec<Nalez> {
    let mut out: Vec<Nalez> = Vec::new();
    let pridej =
        |exe: PathBuf, idx: Option<usize>, poznamka: Option<String>, out: &mut Vec<Nalez>| {
            let exe = kanon(&exe);
            let k = norm(&exe);
            if let Some(n) = out.iter_mut().find(|n| norm(&n.path) == k) {
                n.na_path.extend(idx);
                n.pouziti.extend(poznamka);
                return;
            }
            let root = exe.parent().unwrap_or(Path::new("")).to_path_buf();
            let mut n = Nalez::novy("python", Some(exe.clone()), exe.clone(), root);
            n.na_path.extend(idx);
            n.pouziti.extend(poznamka);
            n.sonda = Some(Sonda {
                exe,
                args: vec!["--version"],
                limit_ms: 3000,
                cti: cti_verzi,
            });
            out.push(n);
        };

    // PEP 514: registrace pro spouštěč `py` (instalátor z python.org i Store).
    let koreny: [(RegKey, &str); 3] = [
        (HKEY_CURRENT_USER, r"SOFTWARE\Python"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Python"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Python"),
    ];
    for (root, klic) in koreny {
        for firma in registry::enum_subkeys(root, klic) {
            if firma.eq_ignore_ascii_case("PyLauncher") {
                continue;
            }
            for tag in registry::enum_subkeys(root, &format!(r"{klic}\{firma}")) {
                let ip = format!(r"{klic}\{firma}\{tag}\InstallPath");
                let exe = registry::read_string(root, &ip, "ExecutablePath")
                    .map(PathBuf::from)
                    .or_else(|| {
                        registry::read_string(root, &ip, "")
                            .map(|d| PathBuf::from(d).join("python.exe"))
                    });
                if let Some(exe) = exe.filter(|p| p.is_file()) {
                    pridej(
                        exe,
                        None,
                        Some(format!("Registrováno pro spouštěč py: {firma}\\{tag}")),
                        &mut out,
                    );
                }
            }
        }
    }

    let wa = norm(&env.localappdata.join(r"Microsoft\WindowsApps"));
    let store = store_python(env);
    for jm in ["python", "python3"] {
        for (p, i) in env.najdi(jm) {
            if norm(p.parent().unwrap_or(Path::new(""))) == wa && !store {
                // Jen zástupce Storu: nespouštět, nehlásit jako instalaci.
                continue;
            }
            pridej(p, Some(i), None, &mut out);
        }
    }

    for zakl in [
        env.localappdata.join(r"Programs\Python"),
        env.programfiles.clone(),
        PathBuf::from(r"C:\"),
    ] {
        for e in std::fs::read_dir(&zakl).into_iter().flatten().flatten() {
            let jm = e.file_name().to_string_lossy().to_lowercase();
            if jm.starts_with("python") {
                let exe = e.path().join("python.exe");
                if exe.is_file() {
                    pridej(exe, None, None, &mut out);
                }
            }
        }
    }
    out
}

/// Zástupce Storu na PATH před skutečným Pythonem: index složky, nebo None.
fn python_zastupce(env: &Prostredi) -> Option<usize> {
    if store_python(env) {
        return None;
    }
    let wa = norm(&env.localappdata.join(r"Microsoft\WindowsApps"));
    env.najdi("python")
        .into_iter()
        .find(|(p, _)| norm(p.parent().unwrap_or(Path::new(""))) == wa)
        .map(|(_, i)| i)
}

/// pip ke každému Pythonu: verze z `pip-X.dist-info`, bez spouštění.
fn najdi_pip(env: &Prostredi, pythony: &[Nalez]) -> Vec<Nalez> {
    let mut out = Vec::new();
    let pip_na_path: Vec<(String, usize)> = env
        .najdi("pip")
        .into_iter()
        .map(|(p, i)| (norm(&kanon(&p)), i))
        .collect();
    for py in pythony {
        let Some(exe) = &py.exe else { continue };
        let site = py.root.join(r"Lib\site-packages");
        let verze = std::fs::read_dir(&site)
            .into_iter()
            .flatten()
            .flatten()
            .find_map(|e| {
                let jm = e.file_name().to_string_lossy().to_string();
                jm.strip_prefix("pip-")
                    .and_then(|r| r.strip_suffix(".dist-info"))
                    .map(str::to_string)
            });
        let Some(verze) = verze else { continue };
        let skript = py.root.join(r"Scripts\pip.exe");
        let path = if skript.is_file() {
            skript
        } else {
            site.join("pip")
        };
        let mut n = Nalez::novy("pip", Some(exe.clone()), path.clone(), py.root.clone());
        n.verze = Some(verze);
        // Klíč z Pythonu: pip patří k němu a příkaz běží přes jeho exe.
        n.klic = Some(hash(&norm(exe)));
        let k = norm(&path);
        n.na_path = pip_na_path
            .iter()
            .filter(|(p, _)| *p == k)
            .map(|(_, i)| *i)
            .collect();
        out.push(n);
    }
    out
}

/// `JAVA_VERSION="21.0.2"` a `IMPLEMENTOR="…"` ze souboru `release`.
fn cti_release(text: &str) -> (Option<String>, Option<String>) {
    let mut verze = None;
    let mut vyrobce = None;
    for r in text.lines() {
        if let Some(v) = r.strip_prefix("JAVA_VERSION=") {
            verze = Some(v.trim().trim_matches('"').to_string()).filter(|s| !s.is_empty());
        } else if let Some(v) = r.strip_prefix("IMPLEMENTOR=") {
            vyrobce = Some(v.trim().trim_matches('"').to_string()).filter(|s| !s.is_empty());
        }
    }
    (verze, vyrobce)
}

/// `java.home = C:\…` z `java -XshowSettings:properties -version`.
fn cti_java_home(text: &str) -> Option<PathBuf> {
    text.lines()
        .find_map(|r| r.trim().strip_prefix("java.home"))
        .map(|r| r.trim_start().trim_start_matches('=').trim())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

fn najdi_javu(env: &Prostredi) -> Vec<Nalez> {
    // Kořeny instalací (bez \bin) + odkud se o nich ví.
    let mut koreny: Vec<(PathBuf, Vec<usize>, Vec<String>)> = Vec::new();
    let pridej = |root: PathBuf,
                  idx: Option<usize>,
                  pozn: Option<String>,
                  k: &mut Vec<(PathBuf, Vec<usize>, Vec<String>)>| {
        let root = kanon(&root);
        if !root.join(r"bin\java.exe").is_file() {
            return;
        }
        let n = norm(&root);
        if let Some(x) = k.iter_mut().find(|x| norm(&x.0) == n) {
            x.1.extend(idx);
            x.2.extend(pozn);
        } else {
            k.push((root, idx.into_iter().collect(), pozn.into_iter().collect()));
        }
    };

    // Registr: Oracle (JavaSoft) a distribuce, které se registrují vlastním klíčem.
    for base in [r"SOFTWARE", r"SOFTWARE\WOW6432Node"] {
        for druh in [
            "JDK",
            "Java Development Kit",
            "Java Runtime Environment",
            "JRE",
        ] {
            let k = format!(r"{base}\JavaSoft\{druh}");
            for v in registry::enum_subkeys(HKEY_LOCAL_MACHINE, &k) {
                if let Some(h) =
                    registry::read_string(HKEY_LOCAL_MACHINE, &format!(r"{k}\{v}"), "JavaHome")
                {
                    pridej(PathBuf::from(h), None, None, &mut koreny);
                }
            }
        }
        for vyrobce in ["Eclipse Adoptium", "AdoptOpenJDK", "Microsoft", "Semeru"] {
            for druh in ["JDK", "JRE"] {
                let k = format!(r"{base}\{vyrobce}\{druh}");
                for v in registry::enum_subkeys(HKEY_LOCAL_MACHINE, &k) {
                    for jvm in ["hotspot", "openj9"] {
                        if let Some(h) = registry::read_string(
                            HKEY_LOCAL_MACHINE,
                            &format!(r"{k}\{v}\{jvm}\MSI"),
                            "Path",
                        ) {
                            pridej(PathBuf::from(h), None, None, &mut koreny);
                        }
                    }
                }
            }
        }
        let zulu = format!(r"{base}\Azul Systems\Zulu");
        for v in registry::enum_subkeys(HKEY_LOCAL_MACHINE, &zulu) {
            if let Some(h) = registry::read_string(
                HKEY_LOCAL_MACHINE,
                &format!(r"{zulu}\{v}"),
                "InstallationPath",
            ) {
                pridej(PathBuf::from(h), None, None, &mut koreny);
            }
        }
    }

    // Obvyklé složky + JDK stažená IDE (IntelliJ: ~/.jdks).
    let mut slozky: Vec<PathBuf> = Vec::new();
    for pf in [&env.programfiles, &env.programfiles86] {
        for v in [
            "Java",
            "Eclipse Adoptium",
            "AdoptOpenJDK",
            "Microsoft",
            "Zulu",
            "Amazon Corretto",
            "BellSoft",
            "Semeru",
            "OpenJDK",
        ] {
            slozky.push(pf.join(v));
        }
    }
    slozky.push(env.profil.join(".jdks"));
    for s in slozky {
        for e in std::fs::read_dir(&s).into_iter().flatten().flatten() {
            pridej(e.path(), None, None, &mut koreny);
        }
    }
    if let Some(h) = env.prom("JAVA_HOME") {
        pridej(PathBuf::from(h), None, None, &mut koreny);
    }

    // PATH: `…\jdk\bin\java.exe` přímo, nebo spouštěč Oracle (javapath),
    // jehož skutečný domov prozradí sama Java.
    let hity = env.najdi("java");
    let spoustece: Vec<(PathBuf, PathBuf, usize)> = hity
        .iter()
        .filter_map(|(p, i)| {
            let c = kanon(p);
            let r = koren(&c);
            if r.join("release").is_file()
                || r.join(r"lib\rt.jar").is_file()
                || r.join(r"lib\modules").is_file()
            {
                pridej(r, Some(*i), None, &mut koreny);
                None
            } else {
                Some((p.clone(), c, *i))
            }
        })
        .collect();
    let domovy = paralelne(spoustece, VLAKEN, |(puvodni, exe, i)| {
        let v = spust(
            &exe,
            &["-XshowSettings:properties", "-version"],
            Duration::from_secs(6),
            env,
        );
        (puvodni, i, v.and_then(|v| cti_java_home(&v.vse())))
    });
    for (puvodni, i, domov) in domovy {
        // Ukazuje se cesta z PATH (…\javapath\java.exe), ne cíl symlinku.
        let pozn = format!("Spouštěč na PATH: {}", zobraz_cestu(&puvodni));
        if let Some(d) = domov {
            pridej(d, Some(i), Some(pozn), &mut koreny);
        }
    }

    koreny
        .into_iter()
        .map(|(root, na_path, pouziti)| {
            let exe = root.join(r"bin\java.exe");
            let mut n = Nalez::novy("java", Some(exe.clone()), root.clone(), root.clone());
            n.na_path = na_path;
            n.pouziti = pouziti;
            let (verze, vyrobce) = std::fs::read_to_string(root.join("release"))
                .map(|t| cti_release(&t))
                .unwrap_or((None, None));
            n.verze = verze;
            if n.verze.is_none() {
                n.sonda = Some(Sonda {
                    exe,
                    args: vec!["-version"],
                    limit_ms: 6000,
                    cti: cti_verzi,
                });
            }
            let jdk = root.join(r"bin\javac.exe").is_file();
            n.pouziti.insert(
                0,
                match (jdk, vyrobce) {
                    (true, Some(v)) => format!("JDK (s kompilátorem javac), distribuce {v}"),
                    (true, None) => "JDK (s kompilátorem javac)".into(),
                    (false, Some(v)) => format!("JRE (jen běhové prostředí), distribuce {v}"),
                    (false, None) => "JRE (jen běhové prostředí)".into(),
                },
            );
            n
        })
        .collect()
}

/// `default_toolchain = "…"` ze settings.toml rustupu.
fn cti_vychozi_toolchain(text: &str) -> Option<String> {
    text.lines().find_map(|r| {
        let r = r.trim();
        let v = r
            .strip_prefix("default_toolchain")?
            .trim_start()
            .strip_prefix('=')?;
        Some(v.trim().trim_matches('"').to_string()).filter(|s| !s.is_empty())
    })
}

fn najdi_rust(env: &Prostredi) -> Vec<Nalez> {
    let mut out = Vec::new();
    let home = env.rustup_home();
    let vychozi = std::fs::read_to_string(home.join("settings.toml"))
        .ok()
        .and_then(|t| cti_vychozi_toolchain(&t));
    let cargo_bin = norm(&env.cargo_home().join("bin"));
    // Proxy rustupu na PATH (…\.cargo\bin\rustc.exe) spouští výchozí toolchain.
    let proxy_idx: Vec<usize> = env
        .najdi("rustc")
        .into_iter()
        .filter(|(p, _)| norm(p.parent().unwrap_or(Path::new(""))) == cargo_bin)
        .map(|(_, i)| i)
        .collect();
    let mut tc: Vec<PathBuf> = std::fs::read_dir(home.join("toolchains"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join(r"bin\rustc.exe").is_file())
        .collect();
    tc.sort();
    for dir in tc {
        let jm = dir
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let rustc = dir.join(r"bin\rustc.exe");
        let mut n = Nalez::novy("rust", Some(rustc.clone()), dir.clone(), dir.clone());
        n.zdroj = Some("rustup".into());
        n.pouziti.push(format!("Toolchain rustupu: {jm}"));
        let je_vychozi = vychozi.as_deref() == Some(jm.as_str());
        if je_vychozi {
            n.pouziti
                .push("Výchozí toolchain — cargo a rustc v terminálu jsou z něj".into());
            n.na_path = proxy_idx.clone();
        }
        n.aktivni = Some(je_vychozi);
        // Přímo rustc toolchainu, ne proxy: ta by mohla toolchain doinstalovat.
        n.sonda = Some(Sonda {
            exe: rustc,
            args: vec!["--version"],
            limit_ms: 3000,
            cti: cti_verzi,
        });
        out.push(n);
    }
    // Rust nainstalovaný bez rustupu (MSI ze stránek rust-lang).
    for (p, i) in env.najdi("rustc") {
        if norm(p.parent().unwrap_or(Path::new(""))) == cargo_bin {
            continue;
        }
        let c = kanon(&p);
        let mut n = Nalez::novy("rust", Some(c.clone()), c.clone(), koren(&c));
        n.na_path.push(i);
        n.sonda = Some(Sonda {
            exe: c,
            args: vec!["--version"],
            limit_ms: 3000,
            cti: cti_verzi,
        });
        out.push(n);
    }
    out
}

/// Řádky `dotnet --list-sdks` / `--list-runtimes`:
/// „8.0.404 [C:\Program Files\dotnet\sdk]“,
/// „Microsoft.NETCore.App 6.0.36 [C:\Program Files\dotnet\shared\Microsoft.NETCore.App]“.
/// Vrací (jméno nebo "", verze, složka s verzí).
fn cti_dotnet_seznam(text: &str) -> Vec<(String, String, PathBuf)> {
    text.lines()
        .filter_map(|r| {
            let r = r.trim();
            let (pred, za) = r.split_once(" [")?;
            let dir = za.strip_suffix(']')?;
            let mut slova: Vec<&str> = pred.split_whitespace().collect();
            let verze = slova.pop()?.to_string();
            if !verze.starts_with(|c: char| c.is_ascii_digit()) {
                return None;
            }
            Some((
                slova.join(" "),
                verze.clone(),
                PathBuf::from(dir).join(verze),
            ))
        })
        .collect()
}

fn najdi_dotnet(env: &Prostredi) -> Vec<Nalez> {
    let hity = env.najdi("dotnet");
    let (exe, idx) = match hity.first() {
        Some((p, i)) => (kanon(p), vec![*i]),
        None => (env.programfiles.join(r"dotnet\dotnet.exe"), Vec::new()),
    };
    if !exe.is_file() {
        return Vec::new();
    }
    let limit = Duration::from_secs(5);
    let sdk = spust(&exe, &["--list-sdks"], limit, env)
        .map(|v| cti_dotnet_seznam(&v.out))
        .unwrap_or_default();
    let (seznam, jen_runtime) = if sdk.is_empty() {
        let rt = spust(&exe, &["--list-runtimes"], limit, env)
            .map(|v| cti_dotnet_seznam(&v.out))
            .unwrap_or_default();
        (rt, true)
    } else {
        (sdk, false)
    };
    // Bez global.json bere dotnet nejvyšší SDK — to je ta „aktivní“.
    let nejvyssi = seznam
        .iter()
        .map(|(_, v, _)| v.as_str())
        .max_by(|a, b| porovnej(a, b))
        .map(str::to_string);
    seznam
        .into_iter()
        .map(|(jm, verze, dir)| {
            let mut n = Nalez::novy("dotnet", Some(exe.clone()), dir.clone(), dir.clone());
            if jen_runtime {
                n.pouziti.push(format!("Běhové prostředí {jm} (SDK není nainstalované)"));
                n.aktivni = Some(false);
            } else {
                n.pouziti.push("SDK".into());
                let akt = nejvyssi.as_deref() == Some(verze.as_str());
                if akt {
                    n.pouziti
                        .push("Nejvyšší SDK — použije ho dotnet, pokud projekt neurčí jinak (global.json)".into());
                    n.na_path = idx.clone();
                }
                n.aktivni = Some(akt);
            }
            n.verze = Some(verze);
            n
        })
        .collect()
}

/// Instance Visual Studia z `vswhere -format json`.
fn cti_vswhere(text: &str) -> Vec<(String, PathBuf, Option<String>, String, bool)> {
    let Ok(serde_json::Value::Array(a)) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    a.iter()
        .filter_map(|i| {
            let path = PathBuf::from(i.get("installationPath")?.as_str()?);
            let id = i
                .get("instanceId")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let verze = i
                .get("catalog")
                .and_then(|c| c.get("productDisplayVersion"))
                .and_then(|v| v.as_str())
                .and_then(|s| s.split_whitespace().next())
                .or_else(|| i.get("installationVersion").and_then(|v| v.as_str()))
                .map(str::to_string);
            let jm = i
                .get("displayName")
                .and_then(|v| v.as_str())
                .unwrap_or("Visual Studio")
                .to_string();
            let pre = i
                .get("isPrerelease")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            Some((id, path, verze, jm, pre))
        })
        .collect()
}

fn najdi_msvc(env: &Prostredi) -> Vec<Nalez> {
    let vswhere = env
        .programfiles86
        .join(r"Microsoft Visual Studio\Installer\vswhere.exe");
    if !vswhere.is_file() {
        return Vec::new();
    }
    let Some(v) = spust(
        &vswhere,
        &[
            "-all",
            "-products",
            "*",
            "-prerelease",
            "-format",
            "json",
            "-utf8",
        ],
        Duration::from_secs(8),
        env,
    ) else {
        return Vec::new();
    };
    cti_vswhere(&v.out)
        .into_iter()
        .map(|(id, path, verze, jm, pre)| {
            let mut n = Nalez::novy("msvc", None, path.clone(), path.clone());
            n.verze = verze;
            n.zdroj = Some("Visual Studio".into());
            n.aktivni = Some(false);
            if platne_id(&id) {
                n.klic = Some(id);
            }
            n.pouziti
                .push(if pre { format!("{jm} (Preview)") } else { jm });
            let msvc = std::fs::read_to_string(
                path.join(r"VC\Auxiliary\Build\Microsoft.VCToolsVersion.default.txt"),
            )
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
            n.pouziti.push(match msvc {
                Some(m) => format!("MSVC (cl.exe) {m} — v terminálu přes Developer Command Prompt"),
                None => "Bez komponenty C++ (MSVC)".into(),
            });
            n
        })
        .collect()
}

fn najdi_wsl(env: &Prostredi) -> Vec<Nalez> {
    // Samostatný balíček WSL (Store / MSI) má vlastní wsl.exe a umí --version.
    let balik = env.programfiles.join(r"WSL\wsl.exe");
    if balik.is_file() {
        let mut n = Nalez::novy("wsl", Some(balik.clone()), balik.clone(), koren(&balik));
        n.sonda = Some(Sonda {
            exe: balik,
            args: vec!["--version"],
            limit_ms: 5000,
            cti: cti_verzi,
        });
        n.aktivni = Some(true);
        return vec![n];
    }
    // Vestavěné WSL: služba LxssManager. Jeho wsl.exe se nespouští — bez
    // nainstalovaného WSL umí nabízet instalaci.
    let sluzba = registry::read_string(
        HKEY_LOCAL_MACHINE,
        r"SYSTEM\CurrentControlSet\Services\LxssManager",
        "ImagePath",
    );
    if sluzba.is_some() {
        let exe = env.systemroot.join(r"System32\wsl.exe");
        let mut n = Nalez::novy(
            "wsl",
            None,
            exe.clone(),
            exe.parent().unwrap_or(Path::new("")).to_path_buf(),
        );
        n.pouziti
            .push("Vestavěná verze WSL ve Windows (bez samostatného balíčku)".into());
        n.zdroj = Some("Windows".into());
        n.aktivni = Some(true);
        return vec![n];
    }
    Vec::new()
}

/// Položka „Aplikace a funkce“ (Uninstall). `misto` je prázdné, když
/// instalátor složku nezapsal.
struct Arp {
    nazev: String,
    verze: Option<String>,
    misto: String,
    /// Totéž tak, jak to zapsal instalátor (pro okno odinstalace).
    misto_puvodni: String,
    /// Proč ji Windows nedovolí odebrat samostatně.
    zamek: Option<String>,
    /// Jméno podklíče (u MSI GUID produktu).
    produkt: String,
    uninstall: Option<String>,
    /// SystemComponent=1: Windows položku v seznamu neukazují — součást
    /// něčeho jiného, samostatně se neodinstalovává.
    system: bool,
    /// WindowsInstaller=1: odinstaluje se `msiexec /x {GUID}`.
    msi: bool,
}

/// Položka, kterou samostatně odebrat nejde: `NoRemove`, nebo aktualizace
/// jiného programu. Stejná pravidla i slova jako na stránce Programs
/// (`validate::uninstall_lock_reason`) — tam rozhoduje služba, tady se
/// podle nich jen zašedne koš.
fn zamek_arp(
    nazev: &str,
    no_remove: bool,
    rodic: Option<&str>,
    druh: Option<&str>,
) -> Option<String> {
    let nazev = nazev.trim();
    if no_remove {
        return Some(format!(
            "„{nazev}“ odinstalaci nedovoluje (NoRemove) — Windows ji nenabízejí ani v Nastavení; odebírá se instalátorem toho programu"
        ));
    }
    let aktualizace = rodic.is_some_and(|r| !r.trim().is_empty())
        || druh.is_some_and(|d| {
            ["update", "security update", "hotfix", "service pack"]
                .iter()
                .any(|x| d.trim().eq_ignore_ascii_case(x))
        });
    aktualizace.then(|| {
        format!("„{nazev}“ je aktualizace jiného programu — odebírá se s ním, ne samostatně")
    })
}

fn nacti_arp(env: &Prostredi) -> Vec<Arp> {
    // Kontejnery, které někteří vydavatelé píšou jako InstallLocation —
    // „instalace“ v Program Files by spárovala všechno se vším.
    let zakazane: HashSet<String> = [
        &env.programfiles,
        &env.programfiles86,
        &env.programdata,
        &env.profil,
        &env.appdata,
        &env.localappdata,
        &env.localappdata.join("Programs"),
        &env.systemroot,
    ]
    .iter()
    .map(|p| norm(p))
    .collect();
    let mut out = Vec::new();
    let vetve: [(RegKey, &str); 3] = [
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            HKEY_CURRENT_USER,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
    ];
    for (root, klic) in vetve {
        for sub in registry::enum_subkeys(root, klic) {
            let k = format!(r"{klic}\{sub}");
            // MSI Node.js, python.org a .NET složku nezapisují — prázdné
            // místo se s ničím nespáruje (`pod`), ale odinstalátor se podle
            // jména a verze najde (`odinstalace::arp_pro`).
            let misto_puvodni = registry::read_string(root, &k, "InstallLocation")
                .map(|m| m.trim_matches('"').trim_end_matches(['\\', '/']).to_string())
                .filter(|m| {
                    let m = norm(Path::new(m));
                    m.len() >= 4 && !zakazane.contains(&m)
                })
                .unwrap_or_default();
            let misto = norm(Path::new(&misto_puvodni));
            let Some(nazev) = registry::read_string(root, &k, "DisplayName") else {
                continue;
            };
            let cislo = |v: &str| registry::read_u64(root, &k, v).is_some_and(|x| x == 1);
            let text = |v: &str| registry::read_string(root, &k, v);
            out.push(Arp {
                zamek: zamek_arp(
                    &nazev,
                    cislo("NoRemove"),
                    text("ParentKeyName").as_deref(),
                    text("ReleaseType").as_deref(),
                ),
                misto_puvodni,
                nazev,
                verze: registry::read_string(root, &k, "DisplayVersion"),
                misto,
                produkt: sub.clone(),
                uninstall: registry::read_string(root, &k, "UninstallString"),
                system: cislo("SystemComponent"),
                msi: cislo("WindowsInstaller"),
            });
        }
    }
    out
}

/// Kontext pro určení zdroje (kdo instalaci spravuje).
struct KontextZdroje {
    scoop: Vec<String>,
    choco: String,
    choco_lib: PathBuf,
    winget_balicky: String,
    cargo: String,
    rustup: String,
    nvm: Option<String>,
    npm_global: String,
    windowsapps: String,
    arp: Vec<Arp>,
}

impl KontextZdroje {
    fn novy(env: &Prostredi) -> Self {
        let choco = env.choco_koren();
        KontextZdroje {
            scoop: env.scoop_koreny().iter().map(|p| norm(p)).collect(),
            choco: norm(&choco),
            choco_lib: choco.join("lib"),
            winget_balicky: norm(&env.localappdata.join(r"Microsoft\WinGet\Packages")),
            cargo: norm(&env.cargo_home()),
            rustup: norm(&env.rustup_home()),
            nvm: env.nvm_home().map(|p| norm(&p)),
            npm_global: norm(&env.appdata.join("npm")),
            windowsapps: norm(&env.localappdata.join(r"Microsoft\WindowsApps")),
            arp: nacti_arp(env),
        }
    }

    /// Verze balíčku Chocolatey z `lib\<pkg>\<pkg>.nuspec`.
    fn choco_verze(&self, pkg: &str) -> Option<String> {
        let t =
            std::fs::read_to_string(self.choco_lib.join(pkg).join(format!("{pkg}.nuspec"))).ok()?;
        let a = t.find("<version>")? + "<version>".len();
        let b = t[a..].find("</version>")? + a;
        Some(t[a..b].trim().to_string())
    }
}

/// Za `<koren>\<prefix>\` následující článek cesty (jméno aplikace/balíčku).
fn clanek_za(p: &str, koren: &str) -> Option<String> {
    let zbytek = p.strip_prefix(koren)?.strip_prefix('\\')?;
    zbytek
        .split('\\')
        .next()
        .map(str::to_string)
        .filter(|s| !s.is_empty())
}

/// Původní velikost písmen článku (ID winget a jména aplikací scoop
/// jsou citlivé na zobrazení, ne na porovnání). Počítá se po článcích
/// textu stejně jako v `norm` — „C:“ je jeden článek; `Path::components`
/// by z něj udělal dva (Prefix + RootDir) a vzal by článek o jeden dřív.
fn clanek_puvodni(p: &Path, index: usize) -> Option<String> {
    let s = p.to_string_lossy().replace('/', "\\");
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
    s.split('\\')
        .filter(|c| !c.is_empty())
        .nth(index)
        .map(str::to_string)
}

/// Počet článků normalizované cesty (`c:\users\x\scoop` → 4).
fn pocet_clanku(koren: &str) -> usize {
    koren.split('\\').filter(|s| !s.is_empty()).count()
}

/// npm v aplikaci scoopu „nodejs“, pip v „python“: aplikace patří rodiči.
/// `scoop update nodejs` není aktualizace npm a verze Node.js není verze
/// npm — dítě se vyhodnotí jako samostatná instalace (registr npm, PyPI).
fn aplikace_rodice(d: &Def, app: &str) -> bool {
    PRISLUSNOST.iter().any(|(dite, _)| *dite == d.id) && !app.eq_ignore_ascii_case(d.id)
}

fn urci_zdroj(d: &Def, n: &Nalez, ctx: &KontextZdroje) -> (Option<String>, Option<String>) {
    let p = norm(&n.path);
    let pocet = pocet_clanku;

    for s in &ctx.scoop {
        if pod(&p, s) {
            // Scoop sám: `shims\scoop.cmd` nemá .shim, takže se nerozbalí
            // do `apps\scoop\…` — a spravuje se `scoop update`.
            if d.id == "scoop" {
                return (Some("scoop:scoop".into()), None);
            }
            let app = clanek_za(&p, &format!(r"{s}\apps"))
                .and_then(|_| clanek_puvodni(&n.path, pocet(s) + 1))
                .filter(|a| platne_id(a));
            match app {
                Some(a) if aplikace_rodice(d, &a) => break,
                Some(a) => return (Some(format!("scoop:{a}")), None),
                None => return (Some("scoop".into()), None),
            }
        }
    }
    let choco_pkg = || {
        d.choco.iter().find_map(|pkg| {
            let v = ctx.choco_verze(pkg)?;
            let sedi = n.verze.as_deref().is_none_or(|nv| verze_sedi(nv, &v));
            sedi.then(|| pkg.to_string())
        })
    };
    if pod(&p, &ctx.choco) {
        let pkg = clanek_za(&p, &format!(r"{}\lib", ctx.choco))
            .and_then(|_| clanek_puvodni(&n.path, pocet(&ctx.choco) + 1))
            .filter(|a| !aplikace_rodice(d, a))
            .or_else(choco_pkg)
            .filter(|a| platne_id(a));
        return (
            Some(
                pkg.map(|a| format!("choco:{a}"))
                    .unwrap_or_else(|| "choco".into()),
            ),
            None,
        );
    }
    if pod(&p, &ctx.winget_balicky) {
        // …\WinGet\Packages\Ninja-build.Ninja_Microsoft.Winget.Source_8wekyb3d8bbwe\…
        let id = clanek_puvodni(&n.path, pocet(&ctx.winget_balicky))
            .and_then(|s| s.split('_').next().map(str::to_string))
            .filter(|a| platne_id(a));
        return (
            Some(
                id.map(|a| format!("winget:{a}"))
                    .unwrap_or_else(|| "winget".into()),
            ),
            None,
        );
    }
    if pod(&p, &ctx.cargo) || pod(&p, &ctx.rustup) {
        return (Some("rustup".into()), None);
    }
    if ctx.nvm.as_deref().is_some_and(|nvm| pod(&p, nvm)) {
        return (Some("nvm".into()), None);
    }
    if pod(&p, &ctx.npm_global) {
        return (Some("npm".into()), Some("Globální balíček npm".into()));
    }
    if matches!(d.id, "pnpm" | "yarn") {
        let shim = std::fs::read_to_string(&n.path).unwrap_or_default();
        if shim.to_lowercase().contains("corepack") {
            return (
                Some("corepack".into()),
                Some("Shim Corepacku (součást Node.js)".into()),
            );
        }
    }
    if pod(&p, &ctx.windowsapps) {
        return (Some("Microsoft Store".into()), None);
    }
    // Balíčky .install instalují do Program Files, ale spravuje je choco.
    if let Some(pkg) = choco_pkg().filter(|a| platne_id(a)) {
        return (Some(format!("choco:{pkg}")), None);
    }
    let r = norm(&n.root);
    if let Some(a) = ctx
        .arp
        .iter()
        .find(|a| pod(&r, &a.misto) || pod(&p, &a.misto))
    {
        let pozn = match &a.verze {
            Some(v) => format!("V seznamu aplikací Windows jako „{}“ {v}", a.nazev),
            None => format!("V seznamu aplikací Windows jako „{}“", a.nazev),
        };
        return (Some("installer".into()), Some(pozn));
    }
    (Some("standalone".into()), None)
}

/// Položka „Aplikace a funkce“ (jméno, verze), pod kterou nález leží.
fn arp_nalezu(n: &Nalez, ctx: &KontextZdroje) -> Option<(String, Option<String>)> {
    let (p, r) = (norm(&n.path), norm(&n.root));
    ctx.arp
        .iter()
        .find(|a| pod(&r, &a.misto) || pod(&p, &a.misto))
        .map(|a| (a.nazev.clone(), a.verze.clone()))
}

/// Kořeny, ve kterých se běžící procesy nepárují: „instalace“ ve
/// Windows nebo ve WindowsApps by spárovala půlku systému.
fn obecny_koren(r: &str, env: &Prostredi) -> bool {
    let sys = norm(&env.systemroot);
    pod(r, &sys) || r.ends_with(r"\microsoft\windowsapps") || r.len() < 4
}

fn bezici_procesy() -> Vec<String> {
    let mut buf = Vec::new();
    let Ok(seznam) = win_sys::proc::snapshot_processes(&mut buf) else {
        return Vec::new();
    };
    seznam
        .iter()
        .filter(|p| p.pid > 4)
        .filter_map(|p| win_sys::procinfo::image_path(p.pid))
        .map(|s| norm(Path::new(&s)))
        .collect()
}

/// „Git 2.34.1“ — do historie, souhrnů a hlášení.
fn nazev_instalace(t: &DevTool, i: &DevInstall) -> String {
    match &i.version {
        Some(v) => format!("{} {v}", t.name),
        None => t.name.clone(),
    }
}

fn ted() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Celá detekce. Bez sítě; spouští jen `--version` a podobné dotazy.
fn detekuj() -> DevToolsDto {
    let env = Prostredi::nacti();
    let ctx = KontextZdroje::novy(&env);

    // 1) Nálezy po nástrojích (souběžně: Java, .NET a VS si samy spouští dotazy).
    let defs: Vec<&'static Def> = KATALOG.iter().filter(|d| d.druh != Druh::Pip).collect();
    let mut nalezy: Vec<Nalez> = paralelne(defs, VLAKEN, |d| match d.druh {
        Druh::Jednoduchy => najdi_jednoduchy(&env, d),
        Druh::Python => najdi_python(&env),
        Druh::Java => najdi_javu(&env),
        Druh::Rust => najdi_rust(&env),
        Druh::Dotnet => najdi_dotnet(&env),
        Druh::Msvc => najdi_msvc(&env),
        Druh::Wsl => najdi_wsl(&env),
        Druh::Pip => Vec::new(),
    })
    .into_iter()
    .flatten()
    .collect();

    // 2) Verze, které nejdou přečíst ze souboru — souběžně, s limity.
    let sondy: Vec<(usize, Sonda)> = nalezy
        .iter()
        .enumerate()
        .filter(|(_, n)| n.verze.is_none())
        .filter_map(|(i, n)| n.sonda.clone().map(|s| (i, s)))
        .collect();
    let verze = paralelne(sondy, VLAKEN, |(i, s)| {
        let args: Vec<&str> = s.args.to_vec();
        let v =
            spust(&s.exe, &args, Duration::from_millis(s.limit_ms), &env).and_then(|v| (s.cti)(&v));
        (i, v)
    });
    for (i, v) in verze {
        nalezy[i].verze = v;
    }

    // 3) pip k nalezeným Pythonům (verze z dist-info, bez spouštění).
    let pythony: Vec<&Nalez> = nalezy.iter().filter(|n| n.tool == "python").collect();
    let pythony_vlastni: Vec<Nalez> = pythony
        .iter()
        .map(|n| {
            let mut c = Nalez::novy("python", n.exe.clone(), n.path.clone(), n.root.clone());
            c.verze = n.verze.clone();
            c
        })
        .collect();
    nalezy.extend(najdi_pip(&env, &pythony_vlastni));

    // 4) Sestavení: zdroj, aktivní, „kde se používá“.
    let procesy = bezici_procesy();
    let zastupce_pythonu = python_zastupce(&env);
    let mut tools: Vec<DevTool> = Vec::new();
    for d in KATALOG {
        let moje: Vec<&Nalez> = nalezy.iter().filter(|n| n.tool == d.id).collect();
        if moje.is_empty() {
            continue;
        }
        // Aktivní = nejdřívější výskyt na PATH, pokud ho neurčila detekce.
        let prvni = moje
            .iter()
            .enumerate()
            .filter_map(|(i, n)| n.na_path.iter().min().map(|m| (i, *m)))
            .min_by_key(|(_, m)| *m);
        let urcene = moje.iter().any(|n| n.aktivni.is_some());
        let zastineno_storem =
            d.id == "python" && zastupce_pythonu.is_some_and(|z| prvni.is_none_or(|(_, m)| z < m));

        let mut installs = Vec::new();
        for (i, n) in moje.iter().enumerate() {
            let (zdroj, pozn_zdroje) = match &n.zdroj {
                Some(z) => (Some(z.clone()), None),
                None => urci_zdroj(d, n, &ctx),
            };
            let active = if urcene {
                n.aktivni.unwrap_or(false)
            } else {
                !zastineno_storem && prvni.is_some_and(|(pi, _)| pi == i)
            };
            let mut usage: Vec<String> = Vec::new();
            usage.extend(n.pouziti.iter().cloned());
            usage.extend(pozn_zdroje);
            let mut idx = n.na_path.clone();
            idx.sort_unstable();
            idx.dedup();
            let path_pos = idx.first().map(|i| *i as u32 + 1);
            let path_dir = idx.first().map(|i| zobraz_cestu(&env.path[*i]));
            // Táž složka bývá v PATH víckrát (s lomítkem i bez, systém
            // i uživatel) — řádek „kde se používá“ stačí jednou.
            let mut videne_slozky = HashSet::new();
            idx.retain(|ix| videne_slozky.insert(norm(&env.path[*ix])));
            for (j, ix) in idx.iter().enumerate() {
                let dir = zobraz_cestu(&env.path[*ix]);
                usage.push(if active && j == 0 {
                    format!("PATH: {dir} — tuhle verzi spustí terminál")
                } else if active {
                    format!("PATH: {dir} (další výskyt)")
                } else {
                    format!("PATH: {dir} — zastíněno dřívější položkou PATH")
                });
            }
            if zastineno_storem && !idx.is_empty() {
                usage.push(
                    "Pozor: na PATH je dřív zástupce Microsoft Store — „python“ v terminálu otevře Store".into(),
                );
            }
            let r = norm(&n.root);
            for p in &env.promenne {
                let nazev = p.nazev.to_uppercase();
                if matches!(nazev.as_str(), "PATHEXT" | "TEMP" | "TMP" | "PSMODULEPATH") {
                    continue;
                }
                if p.hodnota.split(';').any(|c| {
                    let c = norm(Path::new(c.trim()));
                    c.len() > 3 && (pod(&c, &r) || pod(&r, &c) && d.druh != Druh::Jednoduchy)
                }) {
                    let kde = if p.uzivatel { "uživatel" } else { "systém" };
                    usage.push(format!("Proměnná {} ({kde}) = {}", p.nazev, p.hodnota));
                }
            }
            if !obecny_koren(&r, &env) {
                let mut pocty: Vec<(String, usize)> = Vec::new();
                for pr in procesy.iter().filter(|pr| pod(pr, &r)) {
                    let jm = pr.rsplit('\\').next().unwrap_or(pr).to_string();
                    match pocty.iter_mut().find(|(j, _)| *j == jm) {
                        Some(x) => x.1 += 1,
                        None => pocty.push((jm, 1)),
                    }
                }
                if !pocty.is_empty() {
                    let s: Vec<String> = pocty
                        .iter()
                        .map(|(j, c)| {
                            if *c > 1 {
                                format!("{j} ({c}×)")
                            } else {
                                j.clone()
                            }
                        })
                        .collect();
                    usage.push(format!("Právě běží: {}", s.join(", ")));
                }
            }
            // nvm-windows přepíná verze odkazem NVM_SYMLINK. Když míří na
            // složku, kterou spravuje instalátor Node.js (MSI), `nvm use`
            // ji přepíše odkazem a MSI pak aktualizuje/odinstaluje něco,
            // co už není jeho — perou se o tutéž složku.
            let nvm_symlink = d.id == "node"
                && zdroj.as_deref() != Some("nvm")
                && env
                    .prom("NVM_SYMLINK")
                    .is_some_and(|s| norm(Path::new(&s)) == r);
            if nvm_symlink {
                usage.push(
                    "Pozor: NVM_SYMLINK ukazuje na tuhle složku — nvm (nvm use) a instalátor Node.js se o ni perou".into(),
                );
            }
            installs.push(DevInstall {
                key: n.klic.clone().unwrap_or_else(|| hash(&norm(&n.path))),
                version: n.verze.clone(),
                path: zobraz_cestu(&n.path),
                active,
                source: zdroj,
                usage,
                update: None,
                path_pos,
                path_dir,
                update_all: false,
                problem: None,
                uninstall: None,
                arp: arp_nalezu(n, &ctx),
                exe: n.exe.clone(),
                root: n.root.clone(),
                arp_odinst: odinstalace::arp_pro(n, &moje, &ctx),
                arp_stav: odinstalace::arp_stav(n, &moje, &ctx),
                winget_nazev: None,
                oprava_npm: None,
                npm_prefix: None,
                nvm_symlink,
            });
        }
        // Aktivní nahoru, pak od nejnovější verze.
        installs.sort_by(|a, b| {
            b.active.cmp(&a.active).then_with(|| {
                porovnej(
                    b.version.as_deref().unwrap_or(""),
                    a.version.as_deref().unwrap_or(""),
                )
            })
        });
        // Stejný klíč dvakrát (dvě cesty ke stejné věci) by UI rozbil seznam.
        let mut videne = HashSet::new();
        installs.retain(|i| videne.insert(i.key.clone()));
        tools.push(DevTool {
            id: d.id.into(),
            category: d.kat.into(),
            name: d.nazev.into(),
            installs,
        });
    }
    propoj(&mut tools);
    npm::zkontroluj_npm(&mut tools, &env);
    DevToolsDto {
        tools,
        scanned_ts: ted(),
    }
}

/// „Patří k“ / „Obsahuje“: npm ve složce Node.js, pip v Pythonu…
fn propoj(tools: &mut [DevTool]) {
    let mut pridat: Vec<(usize, usize, String)> = Vec::new();
    for (dite, rodic) in PRISLUSNOST {
        let (Some(di), Some(ri)) = (
            tools.iter().position(|t| t.id == *dite),
            tools.iter().position(|t| t.id == *rodic),
        ) else {
            continue;
        };
        for (a, c) in tools[di].installs.iter().enumerate() {
            for (b, p) in tools[ri].installs.iter().enumerate() {
                if norm(&c.root) == norm(&p.root) {
                    let v = |i: &DevInstall| {
                        i.version
                            .clone()
                            .map(|v| format!(" {v}"))
                            .unwrap_or_default()
                    };
                    pridat.push((di, a, format!("Patří k: {}{}", tools[ri].name, v(p))));
                    pridat.push((ri, b, format!("Obsahuje: {}{}", tools[di].name, v(c))));
                }
            }
        }
    }
    for (t, i, s) in pridat {
        tools[t].installs[i].usage.push(s);
    }
}

// ─────────────────────── parsery správců ───────────────────────

#[derive(Debug, Clone, PartialEq)]
struct WingetRadek {
    nazev: String,
    id: String,
    verze: String,
    dostupna: Option<String>,
    zdroj: Option<String>,
}

/// Tabulka `winget list` / `winget upgrade`. Hlavička je lokalizovaná
/// („Název ID Verze K dispozici Zdroj“), proto se nespoléhá na slova:
/// sloupec ID začíná na pozici druhého slova hlavičky a zbytek řádku se
/// čte zprava — ID ani verze mezery nemají, zdroj je jedno slovo.
fn parse_winget(text: &str) -> Vec<WingetRadek> {
    let radky: Vec<&str> = text
        .lines()
        .map(|r| r.rsplit('\r').next().unwrap_or(r))
        .collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < radky.len() {
        let pomlcky = radky[i + 1].trim();
        if pomlcky.len() < 10 || !pomlcky.chars().all(|c| c == '-') {
            i += 1;
            continue;
        }
        let hlavicka: Vec<char> = radky[i].chars().collect();
        let zacatek = hlavicka
            .iter()
            .position(|c| !c.is_whitespace())
            .unwrap_or(0);
        let konec_prvniho = hlavicka[zacatek..]
            .iter()
            .position(|c| c.is_whitespace())
            .map(|p| p + zacatek);
        let Some(kp) = konec_prvniho else {
            i += 2;
            continue;
        };
        let Some(b1) = hlavicka[kp..]
            .iter()
            .position(|c| !c.is_whitespace())
            .map(|p| p + kp)
        else {
            i += 2;
            continue;
        };
        i += 2;
        while i < radky.len() {
            let r: Vec<char> = radky[i].chars().collect();
            // Další hlavička (winget upgrade umí vypsat druhou tabulku).
            if i + 1 < radky.len() {
                let dalsi = radky[i + 1].trim();
                if dalsi.len() >= 10 && dalsi.chars().all(|c| c == '-') {
                    break;
                }
            }
            i += 1;
            if r.len() <= b1 || !r[b1 - 1].is_whitespace() {
                continue;
            }
            let nazev: String = r[..b1].iter().collect::<String>().trim().to_string();
            let zbytek: String = r[b1..].iter().collect();
            let mut t: Vec<&str> = zbytek.split_whitespace().collect();
            if t.len() < 2 || nazev.is_empty() {
                continue;
            }
            let id = t.remove(0).to_string();
            let zdroj = match t.last() {
                Some(&z) if matches!(z, "winget" | "msstore") => {
                    t.pop();
                    Some(z.to_string())
                }
                _ => None,
            };
            // „< 1.2.3“ / „> 1.2.3“ je jedna verze se dvěma slovy.
            let mut verze: Vec<String> = Vec::new();
            let mut j = 0;
            while j < t.len() {
                if matches!(t[j], "<" | ">") && j + 1 < t.len() {
                    verze.push(format!("{} {}", t[j], t[j + 1]));
                    j += 2;
                } else {
                    verze.push(t[j].to_string());
                    j += 1;
                }
            }
            if verze.is_empty() || verze.len() > 2 {
                continue;
            }
            out.push(WingetRadek {
                nazev,
                id,
                verze: verze[0].clone(),
                dostupna: verze.get(1).cloned(),
                zdroj,
            });
        }
    }
    out
}

/// `rustup check`: „stable-x86_64-pc-windows-msvc - update available: 1.97.0 (…) -> 1.100.1 (…)“,
/// starší rustup „… - Update available : 1.82.0 (…) -> 1.83.0 (…)“, „… - Up to date : 1.83.0 (…)“.
/// Vrací jméno → stav.
fn parse_rustup_check(text: &str) -> RustupMapa {
    let mut out = HashMap::new();
    for r in text.lines() {
        let Some((jm, stav)) = r.trim().split_once(" - ") else {
            continue;
        };
        let male = stav.to_lowercase();
        let Some((_, za)) = stav.split_once(':') else {
            continue;
        };
        if male.contains("update available") {
            if let Some((a, b)) = za.split_once("->") {
                let (cur, nova) = (najdi_verzi(a), najdi_verzi(b));
                // „1.100.1 (20ddd0171 2026-11-25) -> 1.100.1 (20ddd0171
                // 2026-11-25)“: stejná verze, commit i datum. Toolchain je
                // nový, rustup jen nezapsal otisk manifestu (update-hashes)
                // — typicky když `rustup update` skončil chybou až po
                // instalaci komponent. „update available“ pak hlásí napořád;
                // aktualizace to není.
                if cur.is_some() && a.trim() == b.trim() {
                    out.insert(
                        jm.trim().to_string(),
                        RustupRadek {
                            cur: cur.clone(),
                            latest: cur,
                            aktualizace: false,
                        },
                    );
                    continue;
                }
                // Nightly/beta mají přes aktualizace stejné číslo
                // („1.86.0-nightly (a…) -> 1.86.0-nightly (b…)“) — liší
                // se jen hash a datum, tak ať je v „nejnovější“ vidět.
                let latest = if cur.is_some() && cur == nova {
                    Some(b.trim().to_string())
                } else {
                    nova
                };
                out.insert(
                    jm.trim().to_string(),
                    RustupRadek {
                        cur,
                        latest,
                        aktualizace: true,
                    },
                );
            }
        } else if male.contains("up to date") {
            let v = najdi_verzi(za);
            out.insert(
                jm.trim().to_string(),
                RustupRadek {
                    cur: v.clone(),
                    latest: v,
                    aktualizace: false,
                },
            );
        }
    }
    out
}

/// Stav podle `rustup check`: „zastaralé“ říká rustup sám, číslo verze
/// na to nestačí (nightly i beta zůstávají na stejném čísle).
fn podle_rustupu(cur: Option<&str>, r: &RustupRadek) -> UpdateInfo {
    let mut info = podle(cur, r.latest.clone(), Some("Podle rustup check".into()));
    if info.latest.is_some() {
        info.outdated = r.aktualizace;
    }
    info
}

/// Stav podle řádku `winget list`. Sloupec „Available“ sám nestačí:
/// když se program aktualizoval mimo winget (`bun upgrade`, vlastní
/// aktualizátor), winget pořád eviduje starou verzi a „dostupná“ může
/// být starší než to, co je na disku — instalace pak svítila jako
/// zastaralá navždy. Když verze z detekce nesedí s tou, kterou eviduje
/// winget, rozhoduje porovnání s nainstalovanou.
fn podle_wingetu(cur: Option<&str>, radek: &WingetRadek) -> UpdateInfo {
    let outdated = match (radek.dostupna.as_deref(), cur) {
        (None, _) => false,
        (Some(_), None) => true,
        (Some(d), Some(c)) => {
            verze_sedi(c, &radek.verze) || porovnej(c, d) == std::cmp::Ordering::Less
        }
    };
    let mut note = format!("Podle winget ({})", radek.id);
    let latest = if outdated {
        radek.dostupna.clone()
    } else {
        match cur {
            Some(c) if !verze_sedi(c, &radek.verze) && radek.dostupna.is_some() => {
                note.push_str(&format!(
                    "; winget eviduje starší verzi {} — nainstalovaná je novější (aktualizovaná mimo winget)",
                    radek.verze
                ));
                Some(c.to_string())
            }
            _ => Some(
                radek
                    .dostupna
                    .clone()
                    .unwrap_or_else(|| radek.verze.clone()),
            ),
        }
    };
    UpdateInfo {
        latest,
        outdated,
        command: None,
        note: Some(note),
    }
}

/// `choco outdated -r`: „git|2.45.1|2.47.1|false“ → balík → (současná, nová).
fn parse_choco_outdated(text: &str) -> HashMap<String, (String, String)> {
    text.lines()
        .filter_map(|r| {
            let p: Vec<&str> = r.trim().split('|').collect();
            (p.len() >= 3 && !p[0].is_empty() && p[2].starts_with(|c: char| c.is_ascii_digit()))
                .then(|| (p[0].to_lowercase(), (p[1].to_string(), p[2].to_string())))
        })
        .collect()
}

#[derive(Debug, Default, PartialEq)]
struct ScoopStav {
    /// „Scoop out of date“ — samotný scoop potřebuje `scoop update`.
    scoop_zastaraly: bool,
    /// aplikace → (nainstalovaná, nejnovější)
    aplikace: HashMap<String, (String, String)>,
}

/// `scoop status`. Novější scoop tiskne tabulku (sloupce podle řádku
/// pomlček), starší „Updates are available for:\n    git: 2.45.1 -> 2.47.1“.
fn parse_scoop_status(text: &str) -> ScoopStav {
    let mut st = ScoopStav {
        scoop_zastaraly: text.to_lowercase().contains("scoop out of date"),
        ..Default::default()
    };
    let radky: Vec<&str> = text.lines().collect();
    if let Some(ip) = radky.iter().position(|r| {
        let t = r.trim();
        t.starts_with("----") && t.chars().all(|c| c == '-' || c == ' ')
    }) {
        // Začátky sloupců = začátky skupin pomlček.
        let pom: Vec<char> = radky[ip].chars().collect();
        let mut sloupce = Vec::new();
        for (i, c) in pom.iter().enumerate() {
            if *c == '-' && (i == 0 || pom[i - 1] == ' ') {
                sloupce.push(i);
            }
        }
        let bunka = |r: &[char], k: usize| -> String {
            let a = sloupce.get(k).copied().unwrap_or(usize::MAX);
            let b = sloupce.get(k + 1).copied().unwrap_or(r.len());
            if a >= r.len() {
                return String::new();
            }
            r[a..b.min(r.len())]
                .iter()
                .collect::<String>()
                .trim()
                .to_string()
        };
        for r in &radky[ip + 1..] {
            let c: Vec<char> = r.chars().collect();
            if r.trim().is_empty() {
                continue;
            }
            let (app, nain, nova) = (bunka(&c, 0), bunka(&c, 1), bunka(&c, 2));
            if !app.is_empty() && !nova.is_empty() {
                st.aplikace.insert(app.to_lowercase(), (nain, nova));
            }
        }
    } else {
        for r in &radky {
            let t = r.trim();
            if let Some((app, verze)) = t.split_once(": ") {
                if let Some((a, b)) = verze.split_once("->") {
                    if !app.contains(' ') {
                        st.aplikace.insert(
                            app.to_lowercase(),
                            (a.trim().to_string(), b.trim().to_string()),
                        );
                    }
                }
            }
        }
    }
    st
}

/// `python -m pip index versions pip`: „LATEST:    24.3.1“, jinak první řádek „pip (24.3.1)“.
fn parse_pip_index(text: &str) -> Option<String> {
    for r in text.lines() {
        if let Some(v) = r.trim().strip_prefix("LATEST:") {
            return najdi_verzi(v);
        }
    }
    let prvni = text.lines().find(|r| r.trim_start().starts_with("pip ("))?;
    najdi_verzi(prvni)
}

/// `npm view <balík>@latest version engines.node --json`:
/// `{"version": "12.2.3", "engines.node": "^22.22.2 || >=26.0.0"}`;
/// bez enginů vrátí npm jen `"1.2.3"`.
fn parse_npm_view(text: &str) -> Option<NpmVydani> {
    match serde_json::from_str::<serde_json::Value>(text.trim()).ok()? {
        serde_json::Value::String(v) => Some(NpmVydani {
            verze: v,
            engines: None,
        }),
        o @ serde_json::Value::Object(_) => Some(NpmVydani {
            verze: o.get("version")?.as_str()?.to_string(),
            engines: o
                .get("engines.node")
                .and_then(|e| e.as_str())
                .map(str::to_string),
        }),
        _ => None,
    }
    .filter(|n| n.verze.starts_with(|c: char| c.is_ascii_digit()))
}

/// nodejs.org/dist/index.json → vydání od nejnovějšího. Předběžné
/// („27.0.0-alpha…“) vynechané — nejsou to „nejnovější verze“ pro nikoho.
fn parse_node_index(text: &str) -> NodeIndex {
    let Ok(serde_json::Value::Array(a)) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    a.iter()
        .filter_map(|r| {
            let v = r
                .get("version")?
                .as_str()?
                .trim_start_matches('v')
                .to_string();
            if v.contains('-') {
                return None;
            }
            let s = |k: &str| r.get(k).and_then(|l| l.as_str()).map(str::to_string);
            Some(NodeVydani {
                verze: v,
                lts: s("lts"),
                npm: s("npm"),
            })
        })
        .collect()
}

fn json_pole(text: &str, cesta: &[&str]) -> Option<String> {
    let mut v: serde_json::Value = serde_json::from_str(text).ok()?;
    for k in cesta {
        v = v.get(k)?.clone();
    }
    v.as_str().map(str::to_string)
}

// ─────────────────────────── kontrola ───────────────────────────

#[derive(Debug, Clone)]
struct Zaznam {
    /// Verze instalace v době kontroly (po aktualizaci se přepočítá).
    verze: Option<String>,
    info: UpdateInfo,
    /// Kontrola zjistila lepší zdroj (winget spáruje i ručně instalovaný Git).
    zdroj: Option<String>,
    /// Jméno řádku winget, ze kterého `zdroj` je (důkaz pro odinstalaci).
    winget_nazev: Option<String>,
}

type Mapa = HashMap<(String, String), Zaznam>;

fn exe_nastroje(tools: &[DevTool], id: &str) -> Option<PathBuf> {
    let t = tools.iter().find(|t| t.id == id)?;
    t.installs
        .iter()
        .find(|i| i.active)
        .or_else(|| t.installs.first())
        .and_then(|i| i.exe.clone())
}

fn neznamo(note: &str) -> UpdateInfo {
    UpdateInfo {
        latest: None,
        outdated: false,
        command: None,
        note: Some(note.into()),
    }
}

fn podle(current: Option<&str>, latest: Option<String>, note: Option<String>) -> UpdateInfo {
    match (current, latest) {
        (Some(c), Some(l)) => UpdateInfo {
            outdated: porovnej(c, &l) == std::cmp::Ordering::Less,
            latest: Some(l),
            command: None,
            note,
        },
        (None, Some(l)) => UpdateInfo {
            latest: Some(l),
            outdated: false,
            command: None,
            note: Some("Nainstalovanou verzi se nepodařilo zjistit".into()),
        },
        (_, None) => neznamo(
            note.as_deref()
                .unwrap_or("Nejnovější verzi se nepodařilo zjistit"),
        ),
    }
}

/// Verze „rodiče“ instalace (Node.js k npm, Python k pipu): ten se
/// stejným kořenem. npm z `%APPDATA%\npm` žádný vlastní Node nemá —
/// spustí ho ten, který je na PATH první.
///
/// Složka verze nvm (`nvm\v14.16.1`) ale svůj Node.js mít MUSÍ: když
/// node.exe chybí (osiřelá složka), npm z ní by sice spustil Node.js
/// z PATH, jenže verzi pro ni nelze odvodit od aktivního Node — cíl
/// „npm 10.5.0 pro v14“ podle Node 21 byl přesně ta chyba z diagnózy.
fn verze_rodice(tools: &[DevTool], rodic: &str, i: &DevInstall) -> Option<String> {
    let t = tools.iter().find(|t| t.id == rodic)?;
    let r = norm(&i.root);
    t.installs
        .iter()
        .find(|p| norm(&p.root) == r)
        .or_else(|| {
            (rodic == "node" && i.source.as_deref() != Some("nvm"))
                .then(|| t.installs.iter().find(|p| p.active))
                .flatten()
        })
        .and_then(|p| p.version.clone())
}

/// Nejnovější pip, který daný Python unese (`requires_python` z PyPI JSON).
fn pip_pro_python(json: &str, python: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let sedi = |rp: Option<&str>| match rp.map(str::trim).filter(|s| !s.is_empty()) {
        None => Some(true),
        Some(r) => splnuje_pep440(python, r),
    };
    let info = v.get("info")?;
    let nejnovejsi = info.get("version")?.as_str()?;
    if sedi(info.get("requires_python").and_then(|r| r.as_str())) == Some(true) {
        return Some(nejnovejsi.to_string());
    }
    v.get("releases")?
        .as_object()?
        .iter()
        .filter(|(k, _)| cista_verze(k))
        .filter(|(_, soubory)| {
            let Some(f) = soubory.as_array().and_then(|a| a.first()) else {
                return false;
            };
            let stazeno = f.get("yanked").and_then(|y| y.as_bool()).unwrap_or(false);
            !stazeno && sedi(f.get("requires_python").and_then(|r| r.as_str())) == Some(true)
        })
        .map(|(k, _)| k.clone())
        .max_by(|a, b| porovnej(a, b))
}

/// npm / pnpm / yarn: nejnovější verze, která poběží na Node.js té
/// instalace. Registr hlásí jen absolutně nejnovější — npm 12 na Node 14
/// nainstalovat jde, ale pak už npm nespustí ani sebe.
fn npm_info(tools: &[DevTool], t: &DevTool, i: &DevInstall, v: &Vysledky) -> UpdateInfo {
    let cur = i.version.as_deref();
    let node = verze_rodice(tools, "node", i);
    // npm přibalené k nejnovějšímu vydání téže řady Node.js — to s ním
    // poběží jistě.
    let podle_rady = |proc: String| -> UpdateInfo {
        match npm_rady(v, node.as_deref()) {
            Some((npm, s_node)) => {
                // Uživatel už může mít novější npm, než je přibalené.
                let latest = match cur {
                    Some(c) if porovnej(c, &npm) == std::cmp::Ordering::Greater => c.to_string(),
                    _ => npm.clone(),
                };
                podle(
                    cur,
                    Some(latest),
                    Some(format!(
                        "{proc}; pro Node.js {} je nejnovější npm {npm} (přibalené k Node.js {s_node})",
                        node.as_deref().unwrap_or("?")
                    )),
                )
            }
            None => match npm_rady_kandidat(v, node.as_deref()) {
                // Ani npm z nejnovějšího vydání téže řady tady nepoběží
                // (npm 10.8.2 na Node 20.0.0): nechat současné.
                Some((npm, s_node))
                    if v.npm_engines.get(&npm).is_some_and(|e| e.is_some()) =>
                {
                    podle(
                        cur,
                        cur.map(str::to_string),
                        Some(format!(
                            "{proc}; ani npm {npm} (přibalené k Node.js {s_node}) na něm nepoběží — nejdřív aktualizuj Node.js"
                        )),
                    )
                }
                _ => neznamo(&format!(
                    "{proc}; které npm unese tenhle Node.js, se nepodařilo zjistit"
                )),
            },
        }
    };
    let jmeno = t.name.as_str();
    let n = match v.npm.get(t.id.as_str()) {
        Some(Ok(n)) => n,
        Some(Err(e)) if t.id == "npm" => return podle_rady(e.clone()),
        Some(Err(e)) => return neznamo(e),
        None if t.id == "npm" => return podle_rady("Registr npm se nepodařilo zeptat".into()),
        None => return neznamo("npm nebyl nalezen"),
    };
    if t.id == "yarn" && cur.and_then(hlavni).is_some_and(|m| m >= 2) {
        return UpdateInfo {
            latest: None,
            outdated: false,
            command: None,
            note: Some(format!(
                "Yarn 2+ se verzuje v projektu (yarn set version); klasický Yarn je {}",
                n.verze
            )),
        };
    }
    let kompat = match (&n.engines, &node) {
        (None, _) => Some(true),
        (Some(e), Some(nv)) => splnuje_semver(nv, e),
        (Some(_), None) => None,
    };
    let e = n.engines.as_deref().unwrap_or("");
    let nv = node.as_deref().unwrap_or("?");
    match kompat {
        Some(true) => podle(cur, Some(n.verze.clone()), Some("Podle registru npm".into())),
        Some(false) if t.id == "npm" => podle_rady(format!(
            "npm {} vyžaduje Node.js {e}, tahle instalace běží na {nv}",
            n.verze
        )),
        None if t.id == "npm" => podle_rady(format!(
            "Nejde ověřit, jestli npm {} poběží na Node.js {nv}",
            n.verze
        )),
        Some(false) => UpdateInfo {
            latest: None,
            outdated: false,
            command: None,
            note: Some(format!(
                "{jmeno} {} vyžaduje Node.js {e}, tahle instalace běží na {nv} — nejdřív aktualizuj Node.js",
                n.verze
            )),
        },
        None => neznamo(&format!(
            "Nejde ověřit, jestli {jmeno} {} poběží na Node.js {nv}",
            n.verze
        )),
    }
}

/// Jiné npm ve složce, kam tohle ukládá globální balíčky: přibalené
/// `npm.cmd` mu předá každý příkaz, takže `npm install -g npm` změní
/// jen to druhé a přibalené by svítilo jako zastaralé navždy.
fn npm_v_prefixu<'a>(t: &'a DevTool, i: &DevInstall) -> Option<&'a DevInstall> {
    let p = norm(i.npm_prefix.as_ref()?);
    t.installs
        .iter()
        .find(|o| t.id == "npm" && o.key != i.key && norm(&o.root) == p)
}

/// npm přibalené k nejnovějšímu vydání řady, ve které Node.js je. Jen
/// kandidát: v rámci řady se požadavky zpřísňují (npm 10.8.2 z Node 20.19
/// chce aspoň 20.5). (npm, Node.js)
fn npm_rady_kandidat(v: &Vysledky, node: Option<&str>) -> Option<(String, String)> {
    let hl = node.and_then(hlavni)?;
    let Some(Ok(idx)) = &v.node else {
        return None;
    };
    idx.iter()
        .find(|r| hlavni(&r.verze) == Some(hl) && r.npm.is_some())
        .map(|r| (r.npm.clone().unwrap_or_default(), r.verze.clone()))
}

/// Totéž, ale jen když na TOMHLE Node.js opravdu poběží: je přibalené
/// právě k němu, nebo to říká jeho vlastní `engines.node`.
fn npm_rady(v: &Vysledky, node: Option<&str>) -> Option<(String, String)> {
    let nv = node?;
    npm_rady_kandidat(v, node).filter(|(npm, s_node)| {
        porovnej(s_node, nv) == std::cmp::Ordering::Equal
            || v.npm_engines
                .get(npm)
                .and_then(|e| e.as_deref())
                .is_some_and(|e| splnuje_semver(nv, e) == Some(true))
    })
}

/// Verze npm, u kterých je potřeba zjistit `engines.node`, než se nabídnou.
fn npm_k_overeni(tools: &[DevTool], v: &Vysledky) -> Vec<String> {
    let mut out: Vec<String> = tools
        .iter()
        .filter(|t| t.id == "npm")
        .flat_map(|t| &t.installs)
        .filter_map(|i| verze_rodice(tools, "node", i))
        .filter(|nv| npm_rady(v, Some(nv)).is_none())
        .filter_map(|nv| npm_rady_kandidat(v, Some(&nv)))
        .map(|(npm, _)| npm)
        .filter(|n| cista_verze(n))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Rozbité npm: „nejnovější“ je verze, která na jeho Node.js poběží —
/// klidně nižší než ta nainstalovaná.
fn oprava_npm_info(tools: &[DevTool], i: &DevInstall, v: &Vysledky) -> UpdateInfo {
    let Some(o) = &i.oprava_npm else {
        return neznamo("Rozbitá instalace — není s čím porovnávat");
    };
    let node = verze_rodice(tools, "node", i);
    let cil = npm_rady(v, node.as_deref())
        .map(|(npm, _)| npm)
        .filter(|n| cista_verze(n) && porovnej(n, &o.verze) == std::cmp::Ordering::Greater)
        .unwrap_or_else(|| o.verze.clone());
    oprava_npm_na(&cil)
}

fn oprava_npm_na(cil: &str) -> UpdateInfo {
    UpdateInfo {
        latest: Some(cil.to_string()),
        outdated: true,
        command: None,
        note: Some(format!(
            "Oprava nainstaluje npm {cil}, které na tomhle Node.js poběží"
        )),
    }
}

/// balík → (současná, nová)
type ChocoMapa = HashMap<String, (String, String)>;
#[derive(Debug, Clone, PartialEq)]
struct RustupRadek {
    cur: Option<String>,
    latest: Option<String>,
    /// rustup výslovně hlásí „update available“.
    aktualizace: bool,
}
/// toolchain/rustup → stav
type RustupMapa = HashMap<String, RustupRadek>;

#[derive(Debug, Clone, PartialEq)]
struct NodeVydani {
    verze: String,
    lts: Option<String>,
    /// npm přibalené k tomuhle vydání.
    npm: Option<String>,
}
/// Od nejnovějšího.
type NodeIndex = Vec<NodeVydani>;

/// `npm view <balík>@latest version engines.node`.
#[derive(Debug, Clone, PartialEq)]
struct NpmVydani {
    verze: String,
    /// Rozsah Node.js, na kterém poběží („^20.17.0 || >=22.9.0“).
    engines: Option<String>,
}

struct Vysledky {
    winget: Option<Result<Vec<WingetRadek>, String>>,
    scoop: Option<Result<ScoopStav, String>>,
    choco: Option<Result<ChocoMapa, String>>,
    rustup: Option<Result<RustupMapa, String>>,
    npm: HashMap<&'static str, Result<NpmVydani, String>>,
    /// verze npm → její `engines.node` (None = nezjištěno).
    npm_engines: HashMap<String, Option<String>>,
    pip: HashMap<String, Result<String, String>>,
    git: Option<Result<String, String>>,
    node: Option<Result<NodeIndex, String>>,
    /// Poslední vydání z GitHubu výrobce: "bun" (jen bez npm), "deno", "wsl".
    github: HashMap<&'static str, Result<String, String>>,
}

/// Poslední (ne předběžné) vydání repozitáře na GitHubu: tag bez předpony.
fn github_posledni(repo: &str, predpona: &str, limit: Duration) -> Result<String, String> {
    let b = http_get(
        "api.github.com",
        &format!("/repos/{repo}/releases/latest"),
        limit,
    )?;
    parse_github_tag(&String::from_utf8_lossy(&b), predpona)
        .ok_or_else(|| "GitHub nevrátil verzi".to_string())
}

fn parse_github_tag(json: &str, predpona: &str) -> Option<String> {
    let t = json_pole(json, &["tag_name"])?;
    let v = t.strip_prefix(predpona).unwrap_or(&t);
    let v = v.trim_start_matches('v');
    cista_verze(v).then(|| v.to_string())
}

fn chyba_spusteni(co: &str, v: Option<Vystup>) -> Result<Vystup, String> {
    match v {
        None => Err(format!("{co}: nespustil se nebo nestihl odpovědět")),
        Some(v) => Ok(v),
    }
}

/// `jen` = kontrolovat jen tyhle nástroje (obnovení po příkazu v konzoli);
/// None = všechny. Spustitelné soubory správců se berou z celé detekce.
fn zkontroluj(tools: &[DevTool], jen: Option<&HashSet<String>>) -> Mapa {
    let env = Prostredi::nacti();
    let chci = |id: &str| jen.is_none_or(|j| j.contains(id));
    let ma = |id: &str| chci(id) && tools.iter().any(|t| t.id == id && !t.installs.is_empty());
    let zdroj_zacina = |pre: &str| {
        tools
            .iter()
            .filter(|t| chci(&t.id))
            .flat_map(|t| &t.installs)
            .any(|i| i.source.as_deref().is_some_and(|s| s.starts_with(pre)))
    };
    // winget páruje skoro všechno — kromě toho, co spravuje někdo jiný.
    let winget = exe_nastroje(tools, "winget").filter(|_| {
        tools
            .iter()
            .any(|t| chci(&t.id) && !matches!(t.id.as_str(), "rust" | "cargo" | "pip" | "npm"))
    });
    let scoop = exe_nastroje(tools, "scoop").filter(|_| zdroj_zacina("scoop"));
    let choco = exe_nastroje(tools, "choco").filter(|_| zdroj_zacina("choco"));
    let rustup = exe_nastroje(tools, "rustup")
        .filter(|_| ["rust", "cargo", "rustup"].iter().any(|i| chci(i)));
    // Rozbité npm se obejde přes npm přibalené k Node.js — i tak jde zjistit,
    // na jakou verzi ho opravit.
    let npm = npm::hlavni_npm(tools).and_then(|i| {
        npm::volani(tools, i).or_else(|| {
            Some(npm::Volani {
                node: i.exe.clone().filter(|_| i.problem.is_none())?,
                cli: None,
            })
        })
    });
    let pipy: Vec<(String, PathBuf)> = tools
        .iter()
        .filter(|t| t.id == "pip" && chci("pip"))
        .flat_map(|t| &t.installs)
        .filter_map(|i| i.exe.clone().map(|e| (i.key.clone(), e)))
        .collect();
    let git = chci("git")
        && tools
            .iter()
            .filter(|t| t.id == "git")
            .flat_map(|t| &t.installs)
            .any(|i| {
                i.version
                    .as_deref()
                    .is_some_and(|v| v.contains(".windows."))
            });
    let lim = Duration::from_secs;

    let mut vys = Vysledky {
        winget: None,
        scoop: None,
        choco: None,
        rustup: None,
        npm: HashMap::new(),
        npm_engines: HashMap::new(),
        pip: HashMap::new(),
        git: None,
        node: None,
        github: HashMap::new(),
    };
    std::thread::scope(|s| {
        let env = &env;
        let h_winget = winget.as_ref().map(|w| {
            s.spawn(move || {
                // --disable-interactivity: bez souhlasu s podmínkami zdroje
                // radši selhat, než viset na otázce. Souhlas za uživatele
                // WinSent nedává.
                let v = spust(w, &["list", "--disable-interactivity"], lim(60), env);
                chyba_spusteni("winget", v).and_then(|v| {
                    let r = parse_winget(&v.out);
                    if r.is_empty() {
                        Err(format!(
                            "winget nevrátil seznam (kód {}: {})",
                            v.kod.map(|k| k.to_string()).unwrap_or_else(|| "?".into()),
                            v.out
                                .lines()
                                .chain(v.err.lines())
                                .rfind(|l| !l.trim().is_empty())
                                .unwrap_or("bez výstupu")
                                .trim()
                        ))
                    } else {
                        Ok(r)
                    }
                })
            })
        });
        let h_scoop = scoop.as_ref().map(|e| {
            s.spawn(move || {
                chyba_spusteni("scoop", spust(e, &["status"], lim(60), env))
                    .map(|v| parse_scoop_status(&v.vse()))
            })
        });
        let h_choco = choco.as_ref().map(|e| {
            s.spawn(move || {
                chyba_spusteni("choco", spust(e, &["outdated", "-r"], lim(90), env))
                    .map(|v| parse_choco_outdated(&v.out))
            })
        });
        let h_rustup = rustup.as_ref().map(|e| {
            s.spawn(move || {
                chyba_spusteni("rustup", spust(e, &["check"], lim(30), env))
                    .map(|v| parse_rustup_check(&v.vse()))
            })
        });
        // Bun je v registru npm oficiálně (balík `bun` od oven-sh).
        let h_npm: Vec<_> = ["npm", "pnpm", "yarn", "bun"]
            .into_iter()
            .filter(|b| ma(b))
            .filter_map(|b| {
                let npm = npm.clone()?;
                Some((
                    b,
                    s.spawn(move || {
                        // I engines.node: nejnovější verze nemusí na Node.js
                        // té které instalace běžet.
                        let balik = format!("{b}@latest");
                        let args = ["view", &balik, "version", "engines.node", "--json"];
                        chyba_spusteni("npm", npm.spust(&args, lim(20), env)).and_then(|v| {
                            parse_npm_view(&v.out)
                                .ok_or_else(|| "npm view nevrátil verzi".to_string())
                        })
                    }),
                ))
            })
            .collect();
        let h_pip: Vec<_> = pipy
            .iter()
            .map(|(k, py)| {
                (
                    k.clone(),
                    s.spawn(move || {
                        chyba_spusteni(
                            "pip",
                            spust(
                                py,
                                &[
                                    "-m",
                                    "pip",
                                    "index",
                                    "versions",
                                    "pip",
                                    "--disable-pip-version-check",
                                ],
                                lim(20),
                                env,
                            ),
                        )
                        .and_then(|v| {
                            parse_pip_index(&v.out)
                                .ok_or_else(|| "pip index nevrátil verzi".to_string())
                        })
                    }),
                )
            })
            .collect();
        let h_git = git.then(|| {
            s.spawn(|| {
                http_get(
                    "api.github.com",
                    "/repos/git-for-windows/git/releases/latest",
                    lim(15),
                )
                .and_then(|b| {
                    json_pole(&String::from_utf8_lossy(&b), &["tag_name"])
                        .map(|t| t.trim_start_matches('v').to_string())
                        .ok_or_else(|| "GitHub nevrátil verzi".to_string())
                })
            })
        });
        // Bun bez npm, Deno a WSL: poslední vydání na GitHubu výrobce.
        let h_bun = (ma("bun") && npm.is_none())
            .then(|| s.spawn(|| github_posledni("oven-sh/bun", "bun-v", lim(15))));
        let h_deno = ma("deno").then(|| s.spawn(|| github_posledni("denoland/deno", "v", lim(15))));
        let h_wsl = tools
            .iter()
            .filter(|t| t.id == "wsl" && chci("wsl"))
            .flat_map(|t| &t.installs)
            .any(|i| i.exe.is_some())
            .then(|| s.spawn(|| github_posledni("microsoft/WSL", "", lim(15))));
        // I kvůli npm: index říká, které npm k jaké řadě Node.js patří.
        let h_node = (ma("node") || ma("npm") || ma("pnpm") || ma("yarn")).then(|| {
            s.spawn(|| {
                http_get("nodejs.org", "/dist/index.json", lim(15))
                    .map(|b| parse_node_index(&String::from_utf8_lossy(&b)))
            })
        });

        fn j<T>(r: std::thread::Result<Result<T, String>>) -> Result<T, String> {
            r.unwrap_or_else(|_| Err("kontrola spadla".to_string()))
        }
        vys.winget = h_winget.map(|h| j(h.join()));
        vys.scoop = h_scoop.map(|h| j(h.join()));
        vys.choco = h_choco.map(|h| j(h.join()));
        vys.rustup = h_rustup.map(|h| j(h.join()));
        vys.npm = h_npm.into_iter().map(|(b, h)| (b, j(h.join()))).collect();
        vys.pip = h_pip.into_iter().map(|(k, h)| (k, j(h.join()))).collect();
        vys.git = h_git.map(|h| j(h.join()));
        vys.node = h_node.map(|h| j(h.join()));
        vys.github = [("bun", h_bun), ("deno", h_deno), ("wsl", h_wsl)]
            .into_iter()
            .filter_map(|(k, h)| h.map(|h| (k, j(h.join()))))
            .collect();
    });

    // Na jakou verzi npm nabídnout aktualizaci nebo opravu: ověřit proti
    // Node.js té instalace, až když je index — obvykle jeden dotaz.
    if let Some(npm) = npm.as_ref().filter(|_| ma("npm")) {
        let env = &env;
        vys.npm_engines = paralelne(npm_k_overeni(tools, &vys), 4, |v| {
            let balik = format!("npm@{v}");
            let args = ["view", &balik, "version", "engines.node", "--json"];
            let e = npm
                .spust(&args, lim(20), env)
                .and_then(|x| parse_npm_view(&x.out))
                .and_then(|n| n.engines);
            (v, e)
        })
        .into_iter()
        .collect();
    }

    // Starý pip bez `pip index` (< 21.2): nejnovější verze z PyPI (jednou).
    // `pip index` sám bere jen verze, které daný Python unese; tady se to
    // musí ohlídat ručně — Python 2.7 skončil u pipu 20.3.4 a „zastaralé →
    // 25.x“ by tam svítilo navždy (aktualizace by nic nezměnila).
    if vys.pip.values().any(|r| r.is_err()) {
        let pypi = http_get("pypi.org", "/pypi/pip/json", lim(15))
            .map(|b| String::from_utf8_lossy(&b).into_owned());
        if let Ok(json) = pypi {
            for (k, r) in vys.pip.iter_mut() {
                if r.is_ok() {
                    continue;
                }
                let py = tools
                    .iter()
                    .filter(|t| t.id == "pip")
                    .flat_map(|t| &t.installs)
                    .find(|i| &i.key == k)
                    .and_then(|i| verze_rodice(tools, "python", i));
                if let Some(v) = py.and_then(|py| pip_pro_python(&json, &py)) {
                    *r = Ok(v);
                }
            }
        }
    }

    vyhodnot(tools, &vys, jen)
}

/// Řádky winget → instalace (nástroj, klíč).
fn sparuj_winget(
    tools: &[DevTool],
    radky: &[WingetRadek],
) -> HashMap<(String, String), WingetRadek> {
    let mut out = HashMap::new();
    for r in radky {
        if !platne_id(&r.id) {
            continue;
        }
        let Some(d) = KATALOG
            .iter()
            .find(|d| d.winget.iter().any(|p| r.id.starts_with(p)))
        else {
            continue;
        };
        // Toolchainy rustupu, cargo, pip a npm spravuje někdo jiný.
        if matches!(d.id, "rust" | "cargo" | "pip" | "npm") {
            continue;
        }
        let Some(t) = tools.iter().find(|t| t.id == d.id) else {
            continue;
        };
        // .NET: SDK, běhové prostředí a desktopové prostředí mají stejné
        // číslo verze — rozhoduje složka, ne verze.
        let dotnet_slozka = match r.id.as_str() {
            id if id.contains(".SDK.") => Some(r"\sdk\"),
            id if id.contains(".DesktopRuntime.") => Some(r"\microsoft.windowsdesktop.app\"),
            id if id.contains(".AspNetCore.") => Some(r"\microsoft.aspnetcore.app\"),
            id if id.contains(".DotNet.Runtime.") => Some(r"\microsoft.netcore.app\"),
            _ => None,
        };
        let kandidati: Vec<&DevInstall> = t
            .installs
            .iter()
            .filter(|i| {
                !i.source.as_deref().is_some_and(|s| {
                    s.starts_with("scoop")
                        || s.starts_with("choco")
                        || matches!(s, "nvm" | "npm" | "corepack")
                })
            })
            .filter(|i| {
                d.id != "dotnet" || dotnet_slozka.is_some_and(|s| i.path.to_lowercase().contains(s))
            })
            .collect();
        let shoda = kandidati
            .iter()
            .find(|i| {
                i.version
                    .as_deref()
                    .is_some_and(|v| verze_sedi(v, &r.verze))
            })
            .copied()
            .or_else(|| {
                // Jiný zápis verze (Java 8: „1.8.0_503“ ↔ „8.0.5030.1“):
                // jen když je kandidát s tou hlavní verzí jediný.
                let hl = hlavni(&r.verze);
                let s: Vec<_> = kandidati
                    .iter()
                    .filter(|i| hl.is_some() && i.version.as_deref().and_then(hlavni) == hl)
                    .collect();
                (s.len() == 1).then(|| *s[0])
            })
            .or_else(|| {
                (kandidati.len() == 1 && r.verze.starts_with(|c: char| !c.is_ascii_digit()))
                    .then(|| kandidati[0])
            });
        if let Some(i) = shoda {
            out.entry((t.id.clone(), i.key.clone()))
                .or_insert_with(|| r.clone());
        }
    }
    // Záloha podle „Aplikací a funkcí“: instalátor výrobce, který winget
    // zná pod jiným ID, než má katalog (nebo nástroj, který v katalogu
    // winget ID nemá). Řádek se páruje jménem položky, pod kterou
    // instalace leží, a jen řádek ze zdroje winget — ten jde aktualizovat
    // `winget upgrade --id`.
    for t in tools {
        if matches!(t.id.as_str(), "rust" | "cargo" | "pip" | "npm") {
            continue;
        }
        for i in &t.installs {
            if out.contains_key(&(t.id.clone(), i.key.clone()))
                || i.source.as_deref() != Some("installer")
            {
                continue;
            }
            let Some((nazev, arp_verze)) = &i.arp else {
                continue;
            };
            let r = radky.iter().find(|r| {
                platne_id(&r.id)
                    && r.zdroj.as_deref() == Some("winget")
                    && jmeno_winget_sedi(&r.nazev, nazev)
                    && arp_verze
                        .as_deref()
                        .or(i.version.as_deref())
                        .is_none_or(|v| verze_sedi(v, &r.verze) || !cista_verze(&r.verze))
            });
            if let Some(r) = r {
                out.insert((t.id.clone(), i.key.clone()), r.clone());
            }
        }
    }
    out
}

/// Jméno z `winget list` proti jménu v „Aplikacích a funkcích“. Winget
/// dlouhá jména ořízne do šířky sloupce a zakončí „…“.
fn jmeno_winget_sedi(winget: &str, arp: &str) -> bool {
    let w = winget.trim();
    match w.strip_suffix('…') {
        Some(zac) if zac.chars().count() >= 8 => arp
            .to_lowercase()
            .starts_with(&zac.trim_end().to_lowercase()),
        _ => w.eq_ignore_ascii_case(arp.trim()),
    }
}

fn vyhodnot(tools: &[DevTool], v: &Vysledky, jen: Option<&HashSet<String>>) -> Mapa {
    let winget = match &v.winget {
        Some(Ok(r)) => sparuj_winget(tools, r),
        _ => HashMap::new(),
    };
    let mut mapa = Mapa::new();
    for t in tools {
        if jen.is_some_and(|j| !j.contains(&t.id)) {
            continue;
        }
        for i in &t.installs {
            let cur = i.version.as_deref();
            let zdroj = i.source.as_deref().unwrap_or("");
            let mut novy_zdroj = None;
            let w = winget.get(&(t.id.clone(), i.key.clone()));

            let info = if let Some(app) = zdroj.strip_prefix("scoop:") {
                match &v.scoop {
                    Some(Ok(st)) if app.eq_ignore_ascii_case("scoop") => UpdateInfo {
                        latest: (!st.scoop_zastaraly)
                            .then(|| cur.unwrap_or("").to_string())
                            .filter(|s| !s.is_empty()),
                        outdated: st.scoop_zastaraly,
                        command: None,
                        note: Some("Podle scoop status".into()),
                    },
                    Some(Ok(st)) => match st.aplikace.get(&app.to_lowercase()) {
                        Some((_, nova)) => UpdateInfo {
                            latest: Some(nova.clone()),
                            outdated: true,
                            command: None,
                            note: Some("Podle scoop status".into()),
                        },
                        None => UpdateInfo {
                            latest: cur.map(str::to_string),
                            outdated: false,
                            command: None,
                            note: Some("Podle scoop status".into()),
                        },
                    },
                    Some(Err(e)) => neznamo(e),
                    None => neznamo("Scoop nebyl nalezen"),
                }
            } else if let Some(pkg) = zdroj.strip_prefix("choco:") {
                match &v.choco {
                    Some(Ok(m)) => match m.get(&pkg.to_lowercase()) {
                        Some((_, nova)) => UpdateInfo {
                            latest: Some(nova.clone()),
                            outdated: true,
                            command: None,
                            note: Some("Podle choco outdated".into()),
                        },
                        None => UpdateInfo {
                            latest: cur.map(str::to_string),
                            outdated: false,
                            command: None,
                            note: Some("Podle choco outdated".into()),
                        },
                    },
                    Some(Err(e)) => neznamo(e),
                    None => neznamo("Chocolatey nebyl nalezen"),
                }
            } else if let (Some(radek), true) = (w, zdroj != "rustup" || t.id == "rustup") {
                // Rustup, který spravuje winget, má `rustup self update`
                // vypnutý — aktualizuje ho jen winget. Dvě cesty („rustup
                // check“ a winget) by nabízely dva příkazy, z nichž jeden
                // nic neudělá; platí winget.
                novy_zdroj = Some(format!("winget:{}", radek.id));
                let mut info = podle_wingetu(cur, radek);
                if t.id == "rustup" {
                    info.note = Some(format!(
                        "{} · rustup spravuje winget (rustup self update je vypnutý); toolchainy aktualizuje rustup update",
                        info.note.unwrap_or_default()
                    ));
                }
                info
            } else if zdroj == "rustup" && matches!(t.id.as_str(), "rust" | "cargo" | "rustup") {
                match &v.rustup {
                    Some(Ok(m)) => {
                        let jm = match t.id.as_str() {
                            "rust" => Path::new(&i.path)
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string()),
                            "rustup" => Some("rustup".to_string()),
                            // cargo z proxy = výchozí toolchain.
                            _ => tools
                                .iter()
                                .find(|x| x.id == "rust")
                                .and_then(|x| x.installs.iter().find(|i| i.active))
                                .and_then(|i| {
                                    Path::new(&i.path)
                                        .file_name()
                                        .map(|n| n.to_string_lossy().to_string())
                                }),
                        };
                        match jm.as_ref().and_then(|j| m.get(j)) {
                            // Cargo se verzuje spolu s Rustem (cargo 1.97 ↔ rustc 1.97),
                            // takže verze toolchainu platí i pro něj.
                            Some(r) => podle_rustupu(cur, r),
                            None if jm
                                .as_deref()
                                .is_some_and(|j| j.starts_with(|c: char| c.is_ascii_digit())) =>
                            {
                                UpdateInfo {
                                    latest: None,
                                    outdated: false,
                                    command: None,
                                    note: Some(
                                        "Toolchain s pevnou verzí — rustup ho neaktualizuje".into(),
                                    ),
                                }
                            }
                            None => neznamo("rustup check o této položce nic neříká"),
                        }
                    }
                    Some(Err(e)) => neznamo(e),
                    None => neznamo("rustup nebyl nalezen"),
                }
            } else if t.id == "npm" && i.problem.is_some() {
                oprava_npm_info(tools, i, v)
            } else if let Some(jine) = npm_v_prefixu(t, i) {
                UpdateInfo {
                    latest: None,
                    outdated: false,
                    command: None,
                    note: Some(format!(
                        "Přibalené k Node.js — mění se jen s ním. Příkaz npm předává práci npm {} ve složce {}; aktualizuje se to",
                        jine.version.as_deref().unwrap_or("?"),
                        jine.root.display()
                    )),
                }
            } else if matches!(t.id.as_str(), "npm" | "pnpm" | "yarn") && zdroj != "corepack" {
                npm_info(tools, t, i, v)
            } else if t.id == "pip" {
                match v.pip.get(&i.key) {
                    Some(Ok(l)) => podle(cur, Some(l.clone()), Some("Podle PyPI".into())),
                    Some(Err(e)) => neznamo(e),
                    None => neznamo("Nejnovější verzi se nepodařilo zjistit"),
                }
            } else if t.id == "git" && cur.is_some_and(|c| c.contains(".windows.")) {
                match &v.git {
                    Some(Ok(l)) => podle(
                        cur,
                        Some(l.clone()),
                        Some("Podle vydání Git for Windows na GitHubu".into()),
                    ),
                    Some(Err(e)) => neznamo(e),
                    None => neznamo("Nejnovější verzi se nepodařilo zjistit"),
                }
            } else if t.id == "node" {
                match &v.node {
                    Some(Ok(idx)) => {
                        let hl = cur.and_then(hlavni);
                        let rada = idx
                            .iter()
                            .find(|r| hl.is_some() && hlavni(&r.verze) == hl)
                            .map(|r| r.verze.clone());
                        let lts = idx.iter().find(|r| r.lts.is_some());
                        // Lichá řada po vydání další LTS skončila: opravy
                        // už nedostane a winget ji ani nenabízí. U nvm
                        // rozhoduje uživatel, které řady si drží.
                        let skoncila = lts.filter(|r| {
                            zdroj != "nvm"
                                && hl.is_some_and(|h| {
                                    h % 2 == 1 && hlavni(&r.verze).is_some_and(|l| l > h)
                                })
                        });
                        match (skoncila, lts) {
                            (Some(r), _) => podle(
                                cur,
                                Some(r.verze.clone()),
                                Some(format!(
                                    "Řada {} už není podporovaná (liché řady žijí půl roku) — náhradou je LTS {} ({})",
                                    hl.unwrap_or(0),
                                    r.verze,
                                    r.lts.clone().unwrap_or_default()
                                )),
                            ),
                            (None, Some(r)) => podle(
                                cur,
                                rada,
                                Some(format!(
                                    "Nejnovější LTS: {} ({}); porovnáno v rámci řady {}",
                                    r.verze,
                                    r.lts.clone().unwrap_or_default(),
                                    hl.unwrap_or(0)
                                )),
                            ),
                            (None, None) => podle(cur, rada, None),
                        }
                    }
                    Some(Err(e)) => neznamo(e),
                    None => neznamo("Nejnovější verzi se nepodařilo zjistit"),
                }
            } else if t.id == "bun" {
                match (v.npm.get("bun"), v.github.get("bun")) {
                    (Some(Ok(n)), _) => podle(
                        cur,
                        Some(n.verze.clone()),
                        Some("Podle registru npm (balík bun)".into()),
                    ),
                    (_, Some(Ok(l))) => podle(
                        cur,
                        Some(l.clone()),
                        Some("Podle vydání oven-sh/bun na GitHubu".into()),
                    ),
                    (Some(Err(e)), _) | (_, Some(Err(e))) => neznamo(e),
                    _ => neznamo("Nejnovější verzi se nepodařilo zjistit"),
                }
            } else if matches!(t.id.as_str(), "deno" | "wsl") && i.exe.is_some() {
                let kde = if t.id == "deno" {
                    "denoland/deno"
                } else {
                    "microsoft/WSL"
                };
                match v.github.get(t.id.as_str()) {
                    Some(Ok(l)) => podle(
                        cur,
                        Some(l.clone()),
                        Some(format!("Podle vydání {kde} na GitHubu")),
                    ),
                    Some(Err(e)) => neznamo(e),
                    None => neznamo("Nejnovější verzi se nepodařilo zjistit"),
                }
            } else if t.id == "msvc" {
                neznamo("Aktualizuje ho Visual Studio Installer (winget ho nenabízí)")
            } else {
                match &v.winget {
                    Some(Err(e)) => neznamo(&format!("Nelze ověřit — {e}")),
                    _ => neznamo("Nelze ověřit — winget ani jiný správce tuhle instalaci nezná"),
                }
            };
            mapa.insert(
                (t.id.clone(), i.key.clone()),
                Zaznam {
                    verze: i.version.clone(),
                    info,
                    winget_nazev: w.filter(|_| novy_zdroj.is_some()).map(|r| r.nazev.clone()),
                    zdroj: novy_zdroj,
                },
            );
        }
    }
    mapa
}

// ─────────────────────── aktualizační příkaz ───────────────────────

/// Zobrazení příkazu: argumenty s mezerou v uvozovkách, jako v terminálu.
fn zobraz_prikaz(argv: &[String]) -> String {
    argv.iter()
        .map(|a| {
            if a.contains(' ') {
                format!("\"{a}\"")
            } else {
                a.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Zobrazení jako v terminálu: `winget upgrade --id Git.Git -e`. Krátké
/// jméno jen tam, kde ho terminál přeloží na tentýž soubor — spustitelný
/// soubor je aktivní instalace svého nástroje (první na PATH). Jinak plná
/// cesta, ať je vidět, co se opravdu spustí. Páruje se `path` (to, co na
/// PATH našel sken), ne `exe`: u pip je `path` Scripts\pip.exe, ale `exe`
/// jeho python.exe — `python` na PATH může být jiný interpret.
fn zobraz_kratce(tools: &[DevTool], argv: &[String]) -> String {
    let Some((exe, zbytek)) = argv.split_first() else {
        return String::new();
    };
    let k = norm(Path::new(exe));
    let aktivni = tools.iter().flat_map(|t| &t.installs).any(|i| {
        i.active
            && i.path_pos.is_some()
            && norm(Path::new(&i.path)) == k
            && i.exe.as_deref().is_some_and(|e| norm(e) == k)
    });
    let jmeno = Path::new(exe)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| aktivni && platne_id(s));
    let mut v = vec![jmeno.unwrap_or_else(|| exe.clone())];
    v.extend(zbytek.iter().cloned());
    zobraz_prikaz(&v)
}

fn je_v_program_files(p: &Path) -> bool {
    let s = norm(p);
    [proc_env("ProgramFiles"), proc_env("ProgramFiles(x86)")]
        .iter()
        .any(|pf| !pf.as_os_str().is_empty() && pod(&s, &norm(pf)))
}

/// Jediné místo, kde vzniká aktualizační příkaz. Argumenty jsou jen:
/// pevné šablony z tohohle bloku, cesty ze skenu (DevInstall.exe, ne
/// text z UI) a ID/jména balíčků, která prošla `platne_id`.
fn sestav_prikaz(tools: &[DevTool], tool: &DevTool, inst: &DevInstall) -> Option<DevCommand> {
    let zdroj = inst.source.as_deref().unwrap_or("");
    let s = |x: &str| x.to_string();
    let cesta = |p: PathBuf| p.to_string_lossy().to_string();
    let uac = Some(s("Pokud instalátor potřebuje práva správce, Windows se zeptá (UAC). WinSent práva nezvyšuje."));

    let (argv, note): (Vec<String>, Option<String>) = if let Some(id) =
        zdroj.strip_prefix("winget:")
    {
        if !platne_id(id) {
            return None;
        }
        // Build Tools přes winget končily 0x8A150006 bez vysvětlení
        // (instalátor VS zakazuje zvýšená práva a neřekne, kdo drží soubory).
        if tool.id == "msvc" {
            return None;
        }
        let w = exe_nastroje(tools, "winget")?;
        // Oracle starou Javu odebere dřív, než nainstaluje novou.
        let note = if id.starts_with("Oracle.JavaRuntimeEnvironment") {
            uac.map(|u| format!("{u} Pozor: balíček Oracle nejdřív odinstaluje starou Javu a pak instaluje novou — když instalace selže nebo ji přerušíš, zůstane počítač bez téhle Javy."))
        } else {
            uac
        };
        // --source winget: bez něj winget hledá i ve Storu a ten se
        // napřed ptá na souhlas s podmínkami. Souhlas s čímkoli
        // (--accept-…-agreements) WinSent za uživatele nedává — winget
        // se zeptá v konzoli.
        (
            vec![
                cesta(w),
                s("upgrade"),
                s("--id"),
                s(id),
                s("-e"),
                s("--source"),
                s("winget"),
            ],
            note,
        )
    } else if let Some(app) = zdroj.strip_prefix("scoop:") {
        if !platne_id(app) {
            return None;
        }
        let e = exe_nastroje(tools, "scoop")?;
        if app.eq_ignore_ascii_case("scoop") {
            (vec![cesta(e), s("update")], None)
        } else {
            (vec![cesta(e), s("update"), s(app)], None)
        }
    } else if let Some(pkg) = zdroj.strip_prefix("choco:") {
        if !platne_id(pkg) {
            return None;
        }
        let e = exe_nastroje(tools, "choco")?;
        (
            vec![cesta(e), s("upgrade"), s(pkg), s("-y")],
            Some(s(
                "Chocolatey potřebuje práva správce — bez nich skončí chybou.",
            )),
        )
    } else if zdroj == "rustup" && matches!(tool.id.as_str(), "rust" | "rustup" | "cargo") {
        let e = exe_nastroje(tools, "rustup")?;
        (
            vec![cesta(e), s("update")],
            Some(s(
                "Aktualizuje všechny toolchainy (a rustup, pokud to nemá vypnuté).",
            )),
        )
    } else {
        // npm/pnpm/yarn: přesná verze z kontroly, nikdy `@latest` — ta
        // nejnovější nemusí na Node.js téhle instalace běžet (npm 12 na
        // Node 14 nainstalovat jde, ale pak už nespustí ani sebe).
        // Kontrola do `latest` dává jen verzi, kterou ten Node unese.
        let presna = || {
            inst.update
                .as_ref()
                .and_then(|u| u.latest.clone())
                .filter(|v| cista_verze(v))
        };
        match tool.id.as_str() {
            "npm" if inst.problem.is_some() => {
                // Rozbité npm se samo neopraví: spustit npm přibalené
                // k Node.js přímo přes node.exe.
                let o = inst.oprava_npm.as_ref()?;
                let v = presna().unwrap_or_else(|| o.verze.clone());
                (
                    vec![
                        cesta(o.node.clone()),
                        cesta(o.cli.clone()),
                        s("install"),
                        s("-g"),
                        format!("npm@{v}"),
                    ],
                    Some(format!(
                        "Oprava: npm {} přibalené k Node.js (spuštěné přímo, ne přes rozbité npm) nainstaluje npm {v}.",
                        o.verze
                    )),
                )
            }
            "npm" if npm_v_prefixu(tool, inst).is_some() => return None,
            "npm" => {
                let e = inst.exe.clone()?;
                let v = presna()?;
                let pozn = match &inst.npm_prefix {
                    Some(p) => Some(format!(
                        "npm ukládá globální balíčky do {}, takže nová verze přibude tam a přibalená zůstane; příkaz npm pak spustí tu novou.",
                        p.display()
                    )),
                    None => je_v_program_files(&e)
                        .then(|| s("npm v Program Files potřebuje zápis do Program Files — bez práv správce skončí chybou EPERM.")),
                };
                (vec![cesta(e), s("install"), s("-g"), format!("npm@{v}")], pozn)
            }
            "pnpm" if zdroj == "npm" => {
                let npm = npm::zdrave(tools)?;
                let v = presna()?;
                (vec![cesta(npm), s("install"), s("-g"), format!("pnpm@{v}")], None)
            }
            "pnpm" if zdroj != "corepack" => {
                let v = presna()?;
                (vec![cesta(inst.exe.clone()?), s("self-update"), v], None)
            }
            "yarn" if zdroj == "npm" => {
                let npm = npm::zdrave(tools)?;
                let v = presna()?;
                (vec![cesta(npm), s("install"), s("-g"), format!("yarn@{v}")], None)
            }
            "pip" => {
                // inst.exe u pipu je jeho Python — aktualizuje se pip právě téhle instalace.
                let py = inst.exe.clone()?;
                (vec![cesta(py), s("-m"), s("pip"), s("install"), s("--upgrade"), s("pip")], None)
            }
            "git" if inst.version.as_deref().is_some_and(|v| v.contains(".windows.")) => (
                vec![cesta(inst.exe.clone()?), s("update-git-for-windows")],
                Some(s("Stáhne a spustí instalátor Git for Windows; ten se může zeptat na práva správce.")),
            ),
            "bun" if zdroj == "npm" => {
                let npm = npm::zdrave(tools)?;
                let v = presna()?;
                (vec![cesta(npm), s("install"), s("-g"), format!("bun@{v}")], None)
            }
            "bun" => (
                vec![cesta(inst.exe.clone()?), s("upgrade")],
                Some(s("bun upgrade stáhne poslední vydání z GitHubu (oven-sh/bun) a nahradí jím bun.exe.")),
            ),
            "deno" if zdroj != "npm" => (
                vec![cesta(inst.exe.clone()?), s("upgrade")],
                Some(s("deno upgrade stáhne poslední vydání a nahradí jím deno.exe.")),
            ),
            "wsl" => (
                vec![cesta(inst.exe.clone()?), s("--update")],
                Some(s("WSL si o práva správce řekne samo (UAC). Běžící distribuce se při aktualizaci vypnou.")),
            ),
            "node" if zdroj == "nvm" => {
                // nvm.exe leží v NVM_HOME, verze Node.js v jeho podsložkách
                // (`<NVM_HOME>\v22.12.0\node.exe`).
                let nvm = inst
                    .root
                    .parent()
                    .map(|d| d.join("nvm.exe"))
                    .filter(|p| p.is_file())?;
                let v = presna()?;
                (
                    vec![cesta(nvm), s("install"), v.clone()],
                    Some(format!(
                        "nvm verzi jen stáhne. Zapne ji až: nvm use {v} (mění odkaz v Program Files — Windows se zeptá na práva správce). Globální balíčky npm se do nové verze nepřenesou."
                    )),
                )
            }
            "node" if matches!(zdroj, "installer" | "standalone") => {
                // winget tuhle instalaci nezná (jinak by zdroj byl winget:…).
                // Sudá řada = LTS, lichá = Current — dokud žije. Skončené
                // liché řadě kontrola za cíl dala LTS (vyšší sudou).
                let w = exe_nastroje(tools, "winget")?;
                let cil = presna().as_deref().and_then(hlavni);
                let lts = inst
                    .version
                    .as_deref()
                    .and_then(hlavni)
                    .is_none_or(|m| m % 2 == 0 || cil.is_some_and(|c| c > m && c % 2 == 0));
                let id = if lts { "OpenJS.NodeJS.LTS" } else { "OpenJS.NodeJS" };
                (
                    vec![
                        cesta(w),
                        s("install"),
                        s("--id"),
                        s(id),
                        s("-e"),
                        s("--source"),
                        s("winget"),
                    ],
                    Some(format!(
                        "winget tuhle instalaci Node.js nezná, takže ji neumí aktualizovat. Tenhle příkaz nainstaluje {} přes winget: instalaci z nodejs.org (MSI) nahradí a dál ji bude spravovat winget; přenosnou verzi (zip) nenahradí — vznikne druhá instalace. Je-li nainstalovaná novější verze, instalátor skončí chybou. {}",
                        if lts { "nejnovější LTS" } else { "nejnovější Current" },
                        uac.clone().unwrap_or_default()
                    )),
                )
            }
            _ => return None,
        }
    };
    // `python -m` dává pracovní složku na začátek sys.path: `pip.py` nebo
    // `pip\` v profilu (kam smí psát kdokoli s právy uživatele) by se
    // spustil místo pipu. System32 nic takového nemá — stejně jako u sond.
    let mut c = hotovy_prikaz(tools, tool, argv, note);
    if inst.nvm_symlink {
        let pozor = "Pozor: NVM_SYMLINK ukazuje na stejnou složku, do které instaluje instalátor Node.js. Po nvm use by tu místo instalace byl odkaz nvm — používej jen jedno z toho.";
        c.note = Some(match c.note {
            Some(n) => format!("{n} {pozor}"),
            None => pozor.into(),
        });
    }
    Some(c)
}

fn hotovy_prikaz(
    tools: &[DevTool],
    tool: &DevTool,
    argv: Vec<String>,
    note: Option<String>,
) -> DevCommand {
    let cwd = if tool.id == "pip" {
        proc_env("SystemRoot").join("System32")
    } else {
        proc_env("USERPROFILE")
    };
    DevCommand {
        display: zobraz_kratce(tools, &argv),
        instalator: je_instalator(&argv),
        argv,
        cwd: Some(cwd.to_string_lossy().to_string()).filter(|s| !s.is_empty() && s != "System32"),
        note,
        skipped: Vec::new(),
    }
}

/// Spustí příkaz instalátor (MSI, setup.exe)? Takový smí běžet jen jeden.
fn je_instalator(argv: &[String]) -> bool {
    let jm = argv
        .first()
        .and_then(|e| Path::new(e).file_stem())
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    matches!(jm.as_str(), "winget" | "choco" | "msiexec" | "wsl")
        || argv.iter().any(|a| a == "update-git-for-windows")
}

/// Proč pro nástroj příkaz není (pro UpdateInfo.note, když je zastaralý).
fn bez_prikazu(tool: &DevTool, inst: &DevInstall) -> &'static str {
    match (tool.id.as_str(), inst.source.as_deref()) {
        (_, Some("nvm")) => {
            "Verzi Node.js přepíná nvm: nvm install <verze> a nvm use <verze> (nvm.exe se nenašlo)"
        }
        (_, Some("corepack")) => "Spravuje ho Corepack: corepack use <nástroj>@latest v projektu",
        ("msvc", _) => "Aktualizuje ho Visual Studio Installer — otevři ho tlačítkem u instalace",
        ("npm", _) if inst.problem.is_some() => "Rozbitá instalace",
        (_, Some("npm")) => "npm je rozbité — nejdřív oprav npm",
        ("node", _) => "Node.js bez winget: nainstaluj winget, nebo novou verzi z nodejs.org",
        ("python", Some("Microsoft Store")) => "Python ze Storu aktualizuje Microsoft Store",
        _ => "Tenhle nástroj aktualizuje jeho vlastní instalátor",
    }
}

// ─────────────────────── aktualizovat vše ───────────────────────

/// Globální nástroje .NET (`dotnet tool install -g`) — jen když nějaké
/// jsou a SDK je aspoň 8 (`dotnet tool update --all` starší SDK nezná).
fn dotnet_ma_nastroje(inst: &DevInstall) -> bool {
    let sdk = inst.path.to_lowercase().contains(r"\sdk");
    let v8 = inst
        .version
        .as_deref()
        .and_then(hlavni)
        .is_some_and(|m| m >= 8);
    let slozka = proc_env("USERPROFILE").join(r".dotnet\tools");
    sdk && v8
        && std::fs::read_dir(slozka).is_ok_and(|rd| {
            rd.flatten().any(|e| {
                e.path()
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("exe"))
            })
        })
}

/// Nabízí se u instalace „Aktualizovat balíčky“? Správci celého počítače
/// (winget, Scoop, rustup…) jen u instalace, kterou spustí terminál;
/// npm, pnpm a pip mají globální balíčky každá instalace své.
fn ma_vse(_tools: &[DevTool], tool: &DevTool, inst: &DevInstall) -> bool {
    let zdroj = inst.source.as_deref().unwrap_or("");
    let hlavni_inst = || {
        tool.installs
            .iter()
            .find(|i| i.active && i.exe.is_some())
            .or_else(|| tool.installs.iter().find(|i| i.exe.is_some()))
            .is_some_and(|i| i.key == inst.key)
    };
    if inst.exe.is_none() || inst.problem.is_some() {
        return false;
    }
    match tool.id.as_str() {
        // Přibalené npm by aktualizovalo tytéž balíčky jako npm v prefixu.
        "npm" => npm_v_prefixu(tool, inst).is_none(),
        "pip" => true,
        "pnpm" => zdroj != "corepack",
        "winget" | "scoop" | "choco" | "rustup" | "cargo" => hlavni_inst(),
        "bun" | "deno" => zdroj != "npm" && hlavni_inst(),
        "dotnet" => inst.active && dotnet_ma_nastroje(inst),
        _ => false,
    }
}

/// Co „Aktualizovat balíčky“ potřebuje vědět mimo detekci.
#[derive(Default)]
struct Doplnky {
    /// Globální balíčky npm a verze, které Node.js unese; None = ještě
    /// nezjištěno.
    npm: Option<Vec<npm::Polozka>>,
    /// Zastaralé balíčky pipu té instalace (`pip list --outdated`); None =
    /// ještě nezjištěno.
    pip: Option<Vec<String>>,
    /// Je nainstalované cargo-update (`cargo install-update`)?
    cargo_update: bool,
    /// Programy z `cargo install` z crates.io (ne z gitu ani z cesty).
    cargo: Vec<String>,
}

/// Balíčky npm po jednom: `npm install -g <balík>@<verze>`. Nikdy
/// `npm update -g` — ten nainstaluje i to, co na tomhle Node.js nepoběží,
/// včetně npm samotného.
#[allow(clippy::type_complexity)]
fn sestav_balicky_npm(
    tools: &[DevTool],
    tool: &DevTool,
    inst: &DevInstall,
    plan: &[npm::Polozka],
) -> Result<(Vec<(String, DevCommand)>, Vec<String>), String> {
    let e = inst
        .exe
        .as_ref()
        .ok_or("npm se nenašlo")?
        .to_string_lossy()
        .to_string();
    let (mut kroky, mut preskoceno) = (Vec::new(), Vec::new());
    for p in plan.iter().filter(|p| npm::platny_balik(&p.balik)) {
        match &p.cil {
            Ok(v) if cista_verze(v) => {
                let argv = vec![
                    e.clone(),
                    "install".into(),
                    "-g".into(),
                    format!("{}@{v}", p.balik),
                ];
                kroky.push((
                    format!("{} {v}", p.balik),
                    hotovy_prikaz(tools, tool, argv, None),
                ));
            }
            Ok(_) => {}
            Err(duvod) => preskoceno.push(format!("{}: {duvod}", p.balik)),
        }
    }
    if kroky.is_empty() {
        return Err(if preskoceno.is_empty() {
            "Všechny globální balíčky npm jsou aktuální — není co aktualizovat. (npm samo se aktualizuje vlastním tlačítkem.)".into()
        } else {
            format!("Není co aktualizovat. {}", preskoceno.join("; "))
        });
    }
    Ok((kroky, preskoceno))
}

/// Jediné místo, kde vzniká příkaz „Aktualizovat balíčky“ (npm viz
/// `sestav_balicky_npm`). Stejná pravidla jako `sestav_prikaz`: pevné
/// šablony, cesty ze skenu, jména balíčků jen přes `platne_id`.
fn sestav_prikaz_vse(
    tools: &[DevTool],
    tool: &DevTool,
    inst: &DevInstall,
    dopl: &Doplnky,
) -> Result<DevCommand, String> {
    if !ma_vse(tools, tool, inst) {
        return Err("Pro tenhle nástroj WinSent „Aktualizovat balíčky“ nemá".into());
    }
    let s = |x: &str| x.to_string();
    let exe = inst.exe.clone().ok_or("Spustitelný soubor nenalezen")?;
    let e = exe.to_string_lossy().to_string();
    let balicky =
        |b: &[String]| -> Vec<String> { b.iter().filter(|x| platne_id(x)).cloned().collect() };
    let (argv, note): (Vec<String>, Option<String>) = match tool.id.as_str() {
        "winget" => (
            vec![e, s("upgrade"), s("--all"), s("--source"), s("winget")],
            Some(s("Aktualizuje všechno, co winget aktualizovat umí — i programy mimo vývojářské nástroje (aplikace ze Storu aktualizuje Store). Instalátory se mohou zeptat na práva správce (UAC).")),
        ),
        "scoop" => (
            vec![e, s("update"), s("*")],
            Some(s("Aktualizuje Scoop a všechny aplikace, které spravuje.")),
        ),
        "choco" => (
            vec![e, s("upgrade"), s("all"), s("-y")],
            Some(s("Chocolatey potřebuje práva správce — bez nich skončí chybou. -y odsouhlasí všechny balíčky předem.")),
        ),
        "pnpm" => (vec![e, s("update"), s("-g")], None),
        "pip" => {
            let b = dopl
                .pip
                .as_deref()
                .ok_or("Zastaralé balíčky pipu ještě nejsou zjištěné")?;
            let b = balicky(b);
            if b.is_empty() {
                return Err("Všechny balíčky tohohle Pythonu jsou aktuální — není co aktualizovat.".into());
            }
            let mut a = vec![e, s("-m"), s("pip"), s("install"), s("--upgrade")];
            a.extend(b);
            (
                a,
                Some(s("Jen balíčky, které pip list --outdated hlásí jako zastaralé. Novější verze může nesedět balíčku, který na staré závisí — pip to na konci vypíše.")),
            )
        }
        "cargo" if dopl.cargo_update => (
            vec![e, s("install-update"), s("-a")],
            Some(s("cargo-update aktualizuje všechny programy z cargo install, které mají novější verzi.")),
        ),
        "cargo" => {
            let b = balicky(&dopl.cargo);
            if b.is_empty() {
                return Err("Žádný program z cargo install (z crates.io, bez vlastních voleb) tu není.".into());
            }
            let mut a = vec![e, s("install")];
            a.extend(b);
            (
                a,
                Some(s("Jen programy z crates.io nainstalované bez vlastních voleb. Ty s --features, --no-default-features, připnutou verzí, jiným profilem nebo cílem tu nejsou — cargo install by je přeložil s výchozími volbami a ty by se ztratily; zachová je cargo-update (cargo install cargo-update). Program nainstalovaný jen s některými --bin cargo přeloží znovu se všemi.")),
            )
        }
        "rustup" => {
            // Rustup od winget aktualizuje winget — druhá cesta by se
            // s ním jen přetahovala.
            let mut a = vec![e, s("update")];
            let winget = inst
                .source
                .as_deref()
                .is_some_and(|z| z.starts_with("winget:"));
            if winget {
                a.push(s("--no-self-update"));
            }
            (
                a,
                Some(s(if winget {
                    "Aktualizuje všechny toolchainy. Samotný rustup spravuje winget."
                } else {
                    "Aktualizuje všechny toolchainy (a rustup, pokud to nemá vypnuté)."
                })),
            )
        }
        "bun" | "deno" => (vec![e, s("upgrade")], None),
        "dotnet" => (
            vec![e, s("tool"), s("update"), s("-g"), s("--all")],
            Some(s("Aktualizuje globální nástroje .NET (dotnet tool install -g).")),
        ),
        _ => return Err("Pro tenhle nástroj WinSent „Aktualizovat balíčky“ nemá".into()),
    };
    Ok(hotovy_prikaz(tools, tool, argv, note))
}

/// Zastaralé balíčky pipu podle klíče instalace — zjištěné na kliknutí
/// „Aktualizovat balíčky“. Spuštění bere seznam odsud (bez sítě), takže
/// poběží přesně ten příkaz, který uživatel viděl.
static PIP_ZASTARALE: Mutex<Option<HashMap<String, Vec<String>>>> = Mutex::new(None);
/// Totéž pro globální balíčky npm.
static NPM_PLANY: Mutex<Option<HashMap<String, Vec<npm::Polozka>>>> = Mutex::new(None);

fn npm_plany<R>(f: impl FnOnce(&mut HashMap<String, Vec<npm::Polozka>>) -> R) -> R {
    let mut g = NPM_PLANY.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(HashMap::new))
}

fn pip_zastarale<R>(f: impl FnOnce(&mut HashMap<String, Vec<String>>) -> R) -> R {
    let mut g = PIP_ZASTARALE.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(HashMap::new))
}

/// Doplňky pro příkaz. `zjistit` = smí jít na síť (pip list --outdated,
/// jen při otevření konzole) a zjišťuje vždy znovu; při spuštění jen
/// z paměti, ať poběží přesně to, co uživatel viděl.
fn doplnky(
    tools: &[DevTool],
    tool: &DevTool,
    inst: &DevInstall,
    zjistit: bool,
) -> Result<Doplnky, String> {
    let mut d = Doplnky::default();
    let env = Prostredi::nacti();
    match tool.id.as_str() {
        "npm" if !zjistit => d.npm = npm_plany(|m| m.get(&inst.key).cloned()),
        "npm" => {
            let v = npm::volani(tools, inst).ok_or("npm se nepodařilo najít")?;
            let node = verze_rodice(tools, "node", inst)
                .ok_or("Nezjistil jsem verzi Node.js, na které npm běží")?;
            let p = npm::zjisti_plan(&v, &node, &env)?;
            npm_plany(|m| m.insert(inst.key.clone(), p.clone()));
            d.npm = Some(p);
        }
        "pip" if !zjistit => {
            d.pip = pip_zastarale(|m| m.get(&inst.key).cloned());
        }
        "pip" => {
            let py = inst.exe.as_ref().ok_or("Python nenalezen")?;
            // --exclude-editable: vývojovou instalaci (pip install -e) by
            // upgrade podle holého jména nahradil cizím balíčkem z PyPI.
            let v = spust(
                py,
                &[
                    "-m",
                    "pip",
                    "list",
                    "--outdated",
                    "--exclude-editable",
                    "--format=json",
                    "--disable-pip-version-check",
                    "--no-input",
                ],
                Duration::from_secs(120),
                &env,
            );
            let b = v
                .as_ref()
                .and_then(|o| knihovny::parse_pip_k_aktualizaci(&o.out))
                .ok_or("pip list --outdated nevrátil seznam (síť, nebo pip neodpovídá)")?;
            pip_zastarale(|m| m.insert(inst.key.clone(), b.clone()));
            d.pip = Some(b);
        }
        "cargo" => {
            let home = env.cargo_home();
            d.cargo_update = home.join(r"bin\cargo-install-update.exe").is_file();
            if !d.cargo_update {
                // Záznam cargo install i s volbami, se kterými se instalovalo
                // (`cargo install --list` je neukáže).
                d.cargo = match std::fs::read_to_string(home.join(".crates2.json")) {
                    Ok(t) => cargo_k_aktualizaci(&t)
                        .ok_or("Záznam cargo install (.crates2.json) nejde přečíst")?,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                    Err(_) => {
                        return Err("Záznam cargo install (.crates2.json) nejde přečíst".into())
                    }
                };
            }
        }
        _ => {}
    }
    Ok(d)
}

/// Programy z `%CARGO_HOME%\.crates2.json`, které holé `cargo install
/// <jméno>` aktualizuje beze ztráty: z crates.io, bez připnuté verze,
/// bez vlastních features, s profilem release a pro tento počítač. Jiné
/// volby by cargo bral jako „neaktuální“ a přeložil s výchozími.
fn cargo_k_aktualizaci(text: &str) -> Option<Vec<String>> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    let hostitel = format!("{}-pc-windows-msvc", std::env::consts::ARCH);
    let mut out: Vec<String> = v
        .get("installs")?
        .as_object()?
        .iter()
        .filter_map(|(klic, info)| {
            // „ripgrep 14.1.0 (registry+https://github.com/rust-lang/crates.io-index)“
            let (hlava, zdroj) = klic.split_once(" (")?;
            let zdroj = zdroj.strip_suffix(')')?;
            let z_crates_io = zdroj == "registry+https://github.com/rust-lang/crates.io-index"
                || zdroj == "sparse+https://index.crates.io/";
            let jmeno = hlava.split_whitespace().next()?;
            let bez_voleb = info.get("version_req").is_none_or(|x| x.is_null())
                && info.get("features")?.as_array()?.is_empty()
                && !info.get("all_features")?.as_bool()?
                && !info.get("no_default_features")?.as_bool()?
                && info.get("profile")?.as_str()? == "release"
                && info
                    .get("target")
                    .is_none_or(|t| t.is_null() || t.as_str() == Some(hostitel.as_str()));
            (z_crates_io && bez_voleb).then(|| jmeno.to_string())
        })
        .collect();
    out.sort();
    out.dedup();
    Some(out)
}

// ─────────────────────────────── cache ───────────────────────────────

const KONTROLA_PLATI: Duration = Duration::from_secs(3600);

#[derive(Default)]
struct Stav {
    detekce: Option<DevToolsDto>,
    kontrola: Option<(Instant, Mapa)>,
}

static STAV: Mutex<Stav> = Mutex::new(Stav {
    detekce: None,
    kontrola: None,
});
/// Dvě souběžná obnovení (dvě karty, dvojklik) by spustila všechno
/// dvakrát; druhé počká a vezme výsledek prvního.
static DETEKCE_BEZI: Mutex<()> = Mutex::new(());
static KONTROLA_BEZI: Mutex<()> = Mutex::new(());

fn stav() -> std::sync::MutexGuard<'static, Stav> {
    STAV.lock().unwrap_or_else(|e| e.into_inner())
}

/// Detekce + výsledky kontroly v jednom. Kontrola stará jen verzí instalace
/// (po aktualizaci) se přepočítá proti tehdejší nejnovější verzi.
fn sloz(dto: &DevToolsDto, mapa: Option<&Mapa>) -> DevToolsDto {
    let mut out = dto.clone();
    if let Some(m) = mapa {
        for t in out.tools.iter_mut() {
            for i in t.installs.iter_mut() {
                if let Some(z) = m.get(&(t.id.clone(), i.key.clone())) {
                    if z.zdroj.is_some() {
                        i.source = z.zdroj.clone();
                        i.winget_nazev = z.winget_nazev.clone();
                    }
                    let mut info = z.info.clone();
                    if z.verze != i.version && i.problem.is_none() {
                        info.outdated = match (&i.version, &info.latest) {
                            (Some(v), Some(l)) => porovnej(v, l) == std::cmp::Ordering::Less,
                            _ => false,
                        };
                    }
                    i.update = Some(info);
                }
            }
        }
    }
    // Rozbité npm, které umíme opravit, se nabídne i bez kontroly verzí —
    // ví se to z disku.
    for i in out.tools.iter_mut().flat_map(|t| t.installs.iter_mut()) {
        if let Some(o) = &i.oprava_npm {
            if !i.update.as_ref().is_some_and(|u| u.outdated) {
                i.update = Some(oprava_npm_na(&o.verze));
            }
        }
    }
    // Příkazy až po přepsání zdrojů (winget ID z kontroly).
    let mista = cesty::Mista::nacti();
    let kopie = out.tools.clone();
    for t in out.tools.iter_mut() {
        let tc = t.clone();
        for i in t.installs.iter_mut() {
            i.update_all = ma_vse(&kopie, &tc, i);
            i.uninstall = Some(odinstalace::info(&kopie, &tc, i, &mista));
            if i.update.is_none() {
                continue;
            }
            let prikaz = sestav_prikaz(&kopie, &tc, i).map(|c| c.display);
            let proc_ne = bez_prikazu(&tc, i);
            if let Some(u) = i.update.as_mut() {
                if prikaz.is_none() && u.outdated {
                    // Původní poznámka (třeba nejnovější LTS) zůstává.
                    u.note = Some(match u.note.take() {
                        Some(n) => format!("{proc_ne}. {n}"),
                        None => proc_ne.into(),
                    });
                }
                u.command = prikaz;
            }
        }
    }
    out
}

fn detekce(force: bool) -> DevToolsDto {
    let _g = DETEKCE_BEZI.lock().unwrap_or_else(|e| e.into_inner());
    if !force {
        if let Some(d) = stav().detekce.clone() {
            return d;
        }
    }
    let d = detekuj();
    stav().detekce = Some(d.clone());
    d
}

fn dotaz(force: bool) -> DevToolsDto {
    let d = detekce(force);
    let st = stav();
    sloz(&d, st.kontrola.as_ref().map(|(_, m)| m))
}

fn kontrola(force: bool) -> DevToolsDto {
    let d = detekce(false);
    let _g = KONTROLA_BEZI.lock().unwrap_or_else(|e| e.into_inner());
    if !force {
        let st = stav();
        if let Some((kdy, m)) = &st.kontrola {
            if kdy.elapsed() < KONTROLA_PLATI {
                return sloz(&d, Some(m));
            }
        }
    } else {
        // Ruční kontrola: starý seznam zastaralých balíčků pipu neplatí.
        pip_zastarale(|m| m.clear());
        npm_plany(|m| m.clear());
    }
    let m = zkontroluj(&d.tools, None);
    let out = sloz(&d, Some(&m));
    stav().kontrola = Some((Instant::now(), m));
    out
}

/// Co má běh aktualizovat.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Rozsah {
    /// Jednu instalaci nástroje.
    Instalace,
    /// Všechno, co instalace spravuje (balíčky, toolchainy).
    Balicky,
    /// Všechny instalace nástroje, které to potřebují.
    Vsechny,
}

impl Rozsah {
    fn z_textu(s: Option<&str>) -> Result<Rozsah, String> {
        match s {
            None | Some("install") => Ok(Rozsah::Instalace),
            Some("packages") => Ok(Rozsah::Balicky),
            Some("installs") => Ok(Rozsah::Vsechny),
            Some(_) => Err("Neznámý rozsah aktualizace".into()),
        }
    }
}

/// (čeho se týká, klíč instalace, příkaz)
type KrokPrikazu = (String, String, DevCommand);

/// Sestavený běh: co vidí uživatel a z čeho se skládá.
struct Sestaveno {
    /// Příkaz pro konzoli; u víc kroků spojený ` && `.
    ukaz: DevCommand,
    kroky: Vec<KrokPrikazu>,
    nazev: String,
    misto: Option<String>,
}

/// Všechny instalace nástroje, které potřebují aktualizovat — po jedné,
/// v pořadí seznamu. Co se vynechá, má důvod.
fn sestav_vsechny(
    tools: &[DevTool],
    t: &DevTool,
) -> Result<(Vec<KrokPrikazu>, Vec<String>), String> {
    let mut kroky: Vec<KrokPrikazu> = Vec::new();
    let mut preskoceno = Vec::new();
    for i in &t.installs {
        let kdo = format!("{} ({})", i.version.as_deref().unwrap_or("?"), i.path);
        let mut vynech = |duvod: &str| preskoceno.push(format!("{kdo}: {duvod}"));
        let prikaz = sestav_prikaz(tools, t, i);
        match (&i.update, prikaz) {
            (_, None) if i.problem.is_some() => {
                vynech(i.problem.as_deref().unwrap_or_default());
            }
            (None, _) => vynech("verze ještě není ověřená"),
            (Some(u), _) if !u.outdated => match &u.latest {
                Some(_) => vynech("je aktuální"),
                None => vynech(u.note.as_deref().unwrap_or("nejde ověřit")),
            },
            (Some(_), None) => vynech(bez_prikazu(t, i)),
            // Dva toolchainy rustupu aktualizuje jeden `rustup update`.
            (Some(_), Some(c)) if kroky.iter().any(|(_, _, k)| k.argv == c.argv) => {
                vynech("aktualizuje ji stejný příkaz jako předchozí");
            }
            (Some(_), Some(c)) => kroky.push((nazev_instalace(t, i), i.key.clone(), c)),
        }
    }
    if kroky.is_empty() {
        return Err(format!("Není co aktualizovat. {}", preskoceno.join("; ")));
    }
    Ok((kroky, preskoceno))
}

/// Běh pro instalaci z cache. `zjistit` = smí doplnit, co chybí (pip list
/// --outdated, npm outdated — jde na síť), jen při otevření konzole.
fn sestav_beh(
    tool_id: &str,
    install_key: &str,
    rozsah: Rozsah,
    zjistit: bool,
) -> Result<Option<Sestaveno>, String> {
    let st = stav();
    let Some(d) = st.detekce.as_ref() else {
        return Err("Seznam nástrojů ještě není načtený".into());
    };
    let d = sloz(d, st.kontrola.as_ref().map(|(_, m)| m));
    drop(st);
    let t = d
        .tools
        .iter()
        .find(|t| t.id == tool_id)
        .ok_or("Neznámý nástroj")?;
    let i = t
        .installs
        .iter()
        .find(|i| i.key == install_key)
        .ok_or("Neznámá instalace")?;
    let jeden = |c: DevCommand| vec![(nazev_instalace(t, i), i.key.clone(), c)];
    let (kroky, preskoceno, nazev) = match rozsah {
        Rozsah::Instalace => match sestav_prikaz(&d.tools, t, i) {
            Some(c) => (jeden(c), Vec::new(), nazev_instalace(t, i)),
            None => return Ok(None),
        },
        Rozsah::Vsechny => {
            let (k, p) = sestav_vsechny(&d.tools, t)?;
            (k, p, format!("{} — všechny instalace", t.name))
        }
        Rozsah::Balicky => {
            let nazev = format!("{} — balíčky", nazev_instalace(t, i));
            if !ma_vse(&d.tools, t, i) {
                return Err("Pro tenhle nástroj WinSent „Aktualizovat balíčky“ nemá".into());
            }
            let dopl = doplnky(&d.tools, t, i, zjistit)?;
            if t.id == "npm" {
                let plan = dopl
                    .npm
                    .as_deref()
                    .ok_or("Zastaralé balíčky npm ještě nejsou zjištěné")?;
                let (k, p) = sestav_balicky_npm(&d.tools, t, i, plan)?;
                let k = k
                    .into_iter()
                    .map(|(n, c)| (n, i.key.clone(), c))
                    .collect();
                (k, p, nazev)
            } else {
                let c = sestav_prikaz_vse(&d.tools, t, i, &dopl)?;
                (jeden(c), Vec::new(), nazev)
            }
        }
    };
    let mut poznamky: Vec<String> = Vec::new();
    if kroky.len() > 1 {
        poznamky.push(format!(
            "{} příkazů po sobě; když jeden selže, další běží dál.",
            kroky.len()
        ));
    }
    for n in kroky.iter().filter_map(|(_, _, c)| c.note.clone()) {
        if !poznamky.contains(&n) {
            poznamky.push(n);
        }
    }
    let ukaz = DevCommand {
        argv: kroky[0].2.argv.clone(),
        display: kroky
            .iter()
            .map(|(_, _, c)| c.display.as_str())
            .collect::<Vec<_>>()
            .join(" && "),
        cwd: kroky[0].2.cwd.clone(),
        note: Some(poznamky.join(" ")).filter(|s| !s.is_empty()),
        skipped: preskoceno,
        instalator: kroky.iter().any(|(_, _, c)| c.instalator),
    };
    Ok(Some(Sestaveno {
        ukaz,
        kroky,
        nazev,
        misto: (rozsah != Rozsah::Vsechny).then(|| i.path.clone()),
    }))
}

/// Po aktualizaci ověřit, že správce ještě jde spustit. U npm skutečným
/// čtecím příkazem — `npm -v` projde i na rozbitém.
fn krok_overeni(tools: &[DevTool], t: &DevTool, i: &DevInstall) -> Option<Krok> {
    let exe = i.exe.clone()?;
    let args: &[&str] = match t.id.as_str() {
        "npm" => &["ls", "-g", "--depth=0", "--json"],
        "pip" => &["-m", "pip", "--version"],
        "scoop" => return None,
        _ => &["--version"],
    };
    // I s cestou: u „Aktualizovat vše“ se ověřuje každá instalace zvlášť.
    let (npm, jmeno) = (t.id == "npm", format!("{} ({})", t.name, i.path));
    let (inst, nody) = (i.clone(), npm::nody(tools));
    Some(Krok::vnitrni("ověření", false, move |hlas, _| {
        let env = Prostredi::nacti();
        let odpovedelo = spust(&exe, args, Duration::from_secs(60), &env);
        // Bez odpovědi se nic netvrdí: npm mohlo být jen pomalé.
        let vime = odpovedelo.is_some();
        let vysl = match odpovedelo {
            None => Err(format!("{jmeno} po aktualizaci neodpovídá")),
            Some(v) if npm => npm::over_vystup_ls(&v.out, &v.err),
            Some(v) if v.kod == Some(0) => Ok(()),
            Some(v) => Err(format!(
                "{jmeno} po aktualizaci nejde spustit: {}",
                v.vse()
                    .lines()
                    .map(str::trim)
                    .find(|r| !r.is_empty())
                    .unwrap_or("bez výstupu")
            )),
        };
        if npm && vime {
            npm::zapis_overeni(&inst, &vysl);
        }
        match vysl {
            Ok(()) => {
                hlas.sys(format!("Ověřeno: {jmeno} se po aktualizaci spustí."));
                Ok(())
            }
            Err(e) if npm && npm::nabidne_opravu(&inst, &nody, &env) => {
                Err(format!("{e}. U npm v seznamu teď bude tlačítko Opravit."))
            }
            Err(e) if npm => Err(match npm::prikaz_opravy(&inst, &nody) {
                Some(p) => format!("{e}. Kdyby npm opravdu nešlo, opraví ho: {p}"),
                None => format!("{e}. Opraví ho nová instalace Node.js z nodejs.org."),
            }),
            Err(e) => Err(e),
        }
    }))
}

/// Koho se dotkne „Aktualizovat balíčky“ správce celého počítače: zastaralé
/// nástroje, které spravuje.
fn hlidat_spravce(tools: &[DevTool], spravce: &str, env: &Prostredi) -> Vec<straz::Hlidat> {
    if !matches!(spravce, "winget" | "choco" | "scoop") {
        return Vec::new();
    }
    let pre = format!("{spravce}:");
    let mut out: Vec<straz::Hlidat> = Vec::new();
    for t in tools {
        for i in &t.installs {
            let jeho = i
                .source
                .as_deref()
                .is_some_and(|s| s == spravce || s.starts_with(&pre));
            if !jeho || !i.update.as_ref().is_some_and(|u| u.outdated) {
                continue;
            }
            if let Some(mut h) = straz::hlidat_pro(t, i, env) {
                // Správce aktualizuje i desítky jiných programů — kvůli
                // jednomu zamčenému se celý běh nezastaví, jen se to řekne.
                h.blokuje = false;
                if t.id == "msvc" {
                    h.rada = "Build Tools raději aktualizuj ve Visual Studio Installeru";
                }
                if !out.contains(&h) {
                    out.push(h);
                }
            }
        }
    }
    out
}

/// Před hromadnou aktualizací správce říct, kdo drží soubory nástrojů,
/// které se chystá přepsat. Nic nezastavuje.
fn krok_upozorneni(tools: &[DevTool], spravce: &str, env: &Prostredi) -> Option<Krok> {
    let hlidat = hlidat_spravce(tools, spravce, env);
    (!hlidat.is_empty()).then(|| {
        Krok::vnitrni("kontrola běžících programů", false, move |hlas, _| {
            let procesy = straz::bezici();
            for h in &hlidat {
                if let Some((_, zprava)) = straz::zkontroluj(h, &procesy) {
                    hlas.sys(format!("{}: {zprava}", h.co));
                }
            }
            Ok(())
        })
    })
}

/// Plán ke spuštění ze sestaveného běhu.
fn plan_behu(tools: &[DevTool], tool_id: &str, rozsah: Rozsah, b: Sestaveno) -> Plan {
    let env = Prostredi::nacti();
    let t = tools.iter().find(|t| t.id == tool_id);
    let inst = |klic: &str| t.and_then(|t| t.installs.iter().find(|i| i.key == klic));
    let prikazy = b.kroky.iter().map(|(_, _, c)| c.display.clone()).collect();
    // Kolikátý krok je pro kterou instalaci poslední — za ním se ověří.
    let overit: Vec<Option<String>> = {
        let klice: Vec<&String> = b.kroky.iter().map(|(_, k, _)| k).collect();
        let chce = rozsah == Rozsah::Balicky || tool_id == "npm";
        klice
            .iter()
            .enumerate()
            .map(|(n, k)| (chce && !klice[n + 1..].contains(k)).then(|| k.to_string()))
            .collect()
    };
    let vic = b.kroky.len() > 1;
    let mut kroky: Vec<Krok> = Vec::new();
    if rozsah == Rozsah::Balicky {
        kroky.extend(krok_upozorneni(tools, tool_id, &env));
    }
    for ((nazev, klic, c), over) in b.kroky.into_iter().zip(overit) {
        let mut k = Krok::program(nazev, c.display, &c.argv, c.cwd);
        k.instalator = c.instalator;
        // choco, msiexec a instalátor Gitu vracejí kódy Windows
        // Installeru: 3010 je „hotovo, po restartu“, ne chyba.
        if c.instalator && k.rodina != vysledek::Rodina::Winget {
            k.rodina = vysledek::Rodina::Instalator;
        }
        // Balíčky správce přepisují svoje soubory, ne soubory nástroje
        // — kromě rustupu, ten mění toolchainy.
        if rozsah != Rozsah::Balicky || tool_id == "rustup" {
            k.hlidat = t
                .zip(inst(&klic))
                .and_then(|(t, i)| straz::hlidat_pro(t, i, &env));
        }
        kroky.push(k);
        // Hned po své instalaci: souhrnná kontrola na konci by ověřila
        // jen tu poslední a o rozbité první by se nikdo nedozvěděl.
        kroky.extend(
            over.and_then(|k| t.zip(inst(&k)))
                .and_then(|(t, i)| krok_overeni(tools, t, i)),
        );
    }
    Plan {
        kroky,
        ohlasit: vic,
        popis: historie::Popis {
            druh: if rozsah == Rozsah::Instalace {
                "update"
            } else {
                "update_all"
            },
            nazev: b.nazev,
            misto: b.misto,
            prikazy,
        },
        nastroje: souvisejici(tools, &[tool_id.to_string()]),
        preskoceno: b.ukaz.skipped,
    }
}

/// Nástroje, kterých se příkaz v konzoli nástroje mohl dotknout: on sám,
/// co k němu patří (npm ↔ Node.js, rustup ↔ Rust ↔ Cargo) a co spravuje
/// (Scoop → aplikace ze Scoopu). winget sahá kamkoli → všechno.
fn souvisejici(tools: &[DevTool], ids: &[String]) -> HashSet<String> {
    let mut out: HashSet<String> = HashSet::new();
    for id in ids {
        if !tools.iter().any(|t| &t.id == id) {
            continue;
        }
        out.insert(id.clone());
        if id == "winget" {
            out.extend(tools.iter().map(|t| t.id.clone()));
        }
        if matches!(id.as_str(), "rust" | "cargo" | "rustup") {
            out.extend(["rust", "cargo", "rustup"].map(String::from));
        }
        for (dite, rodic) in PRISLUSNOST {
            if dite == id {
                out.insert(rodic.to_string());
            }
            if rodic == id {
                out.insert(dite.to_string());
            }
        }
        let pre = format!("{id}:");
        for t in tools {
            if t.installs.iter().any(|i| {
                i.source
                    .as_deref()
                    .is_some_and(|s| s == id || s.starts_with(&pre))
            }) {
                out.insert(t.id.clone());
            }
        }
    }
    out
}

/// Po příkazu v konzoli nástroje (doběhl, selhal, zastavený — cokoli):
/// detekce znovu a kontrola znovu jen pro dotčené nástroje. Výsledky
/// ostatních zůstávají; kontrola, která ještě neproběhla, se nespouští.
fn obnov(ids: &[String]) -> DevToolsDto {
    let d = detekce(true);
    let _g = KONTROLA_BEZI.lock().unwrap_or_else(|e| e.into_inner());
    let chci = souvisejici(&d.tools, ids);
    // Po příkazu se zastaralé balíčky zjistí znovu.
    pip_zastarale(|m| m.clear());
    npm_plany(|m| m.clear());
    if !chci.is_empty() && stav().kontrola.is_some() {
        let m = zkontroluj(&d.tools, Some(&chci));
        let mut st = stav();
        if let Some((_, stara)) = st.kontrola.as_mut() {
            stara.retain(|(t, _), _| !chci.contains(t));
            stara.extend(m);
        }
    }
    let st = stav();
    sloz(&d, st.kontrola.as_ref().map(|(_, m)| m))
}

// ─────────────────────────────── konzole ───────────────────────────────

const MAX_DELKA_RADKU: usize = 4000;

/// Odstraní ANSI sekvence a zpracuje přepisování řádku (`\r`, backspace)
/// tak, jak by ho vykreslil terminál — progress bar se ukáže v konečném
/// stavu místo stovky mezistavů.
fn ocisti_radek(raw: &str) -> Option<String> {
    let raw = raw.strip_suffix('\r').unwrap_or(raw);
    let mut bez = String::with_capacity(raw.len());
    let mut it = raw.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\u{1b}' => match it.next() {
                // CSI: parametry až po koncový znak 0x40–0x7E.
                Some('[') => {
                    for d in it.by_ref() {
                        if ('\u{40}'..='\u{7e}').contains(&d) {
                            break;
                        }
                    }
                }
                // OSC (titulek okna, odkazy): do BEL nebo ESC \.
                Some(']') => {
                    while let Some(d) = it.next() {
                        if d == '\u{7}' {
                            break;
                        }
                        if d == '\u{1b}' {
                            it.next();
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\u{8}' => {
                bez.pop();
            }
            '\r' | '\t' => bez.push(c),
            c if c.is_control() => {}
            c => bez.push(c),
        }
    }
    let prepis = bez.contains('\r');
    // Jako terminál: platí to, co se napsalo po posledním návratu vozíku.
    let posledni = bez.rsplit('\r').next().unwrap_or("");
    let mut s = if prepis { posledni.to_string() } else { bez };
    if prepis && s.trim().is_empty() {
        // Jen smazaný progress bar — žádný řádek.
        return None;
    }
    if s.chars().count() > MAX_DELKA_RADKU {
        s = s.chars().take(MAX_DELKA_RADKU).collect::<String>() + "…";
    }
    Some(s.trim_end().to_string())
}

/// Nedokončený řádek, který čeká na odpověď: „[Y/n]“, „Proceed (Y/n)?“,
/// „Do you agree…? [Y] Yes [N] No:“. Ten se ukáže hned, bez konce řádku.
fn vypada_jako_otazka(s: &str) -> bool {
    let t = s.trim_end();
    t.chars().count() >= 2 && t.ends_with([':', '?', ']', ')', '>'])
}

struct Skladac {
    buf: Vec<u8>,
    posledni: Instant,
}

impl Skladac {
    fn novy() -> Self {
        Skladac {
            buf: Vec::new(),
            posledni: Instant::now(),
        }
    }
    /// Přidá data, vrátí hotové řádky.
    fn pridej(&mut self, data: &[u8]) -> Vec<String> {
        self.posledni = Instant::now();
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();
        while let Some(p) = self.buf.iter().position(|&b| b == b'\n') {
            let radek: Vec<u8> = self.buf.drain(..=p).collect();
            out.extend(ocisti_radek(&dekoduj(&radek[..radek.len() - 1])));
        }
        // Progress bar bez konce řádku: drž jen poslední stav.
        if self.buf.len() > 16 * 1024 {
            if let Some(p) = self.buf.iter().rposition(|&b| b == b'\r') {
                self.buf.drain(..p);
            }
            if self.buf.len() > 64 * 1024 {
                let vse = std::mem::take(&mut self.buf);
                out.extend(ocisti_radek(&dekoduj(&vse)));
            }
        }
        out
    }
    /// Po chvíli ticha: otázka bez konce řádku se ukáže hned.
    fn otazka(&mut self) -> Option<String> {
        if self.buf.is_empty() || self.posledni.elapsed() < Duration::from_millis(400) {
            return None;
        }
        let s = ocisti_radek(&dekoduj(&self.buf))?;
        if vypada_jako_otazka(&s) {
            self.buf.clear();
            Some(s)
        } else {
            None
        }
    }
    fn zbytek(&mut self) -> Option<String> {
        if self.buf.is_empty() {
            return None;
        }
        let vse = std::mem::take(&mut self.buf);
        ocisti_radek(&dekoduj(&vse)).filter(|s| !s.is_empty())
    }
}

// ─────────────────────────────── ikony ───────────────────────────────

/// Ikona = 32×32 RGBA z PE zdrojů spustitelného souboru nástroje.
type Ikona = core_types::proc::IconData;

/// Ikony podle nástroje, i ty, které nevyšly (None) — ať se soubor bez
/// ikony nečte při každém vykreslení znovu. Drží se po celý běh: ikona
/// se s aktualizací nemění a 4 kB na nástroj je méně než nový dotaz.
static IKONY: Mutex<Option<HashMap<String, Option<Ikona>>>> = Mutex::new(None);

/// Soubory, ze kterých se zkusí ikona, v pořadí. Spustitelný soubor
/// nástroje nestačí vždy: u Javy, Rustu a VS detekce hlásí složku,
/// npm/yarn jsou .cmd skripty (ikonu nemají — UI pak ukáže ikonu
/// kategorie, cizí ikona Node.js by klamala) a rustc ikonu nenese,
/// rustup ano.
fn kandidati_ikony(tools: &[DevTool], t: &DevTool, env_pf86: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut inst: Vec<&DevInstall> = t.installs.iter().collect();
    inst.sort_by_key(|i| !i.active);
    for i in inst {
        let p = Path::new(&i.path);
        match t.id.as_str() {
            "msvc" => out.push(p.join(r"Common7\IDE\devenv.exe")),
            "java" => {
                out.push(p.join(r"bin\javaw.exe"));
                out.push(p.join(r"bin\java.exe"));
            }
            _ => {}
        }
        out.extend(i.exe.clone());
        out.push(p.to_path_buf());
    }
    match t.id.as_str() {
        // Build Tools nemají devenv; instalátor VS má ikonu VS.
        "msvc" => out.push(env_pf86.join(r"Microsoft Visual Studio\Installer\setup.exe")),
        "rust" | "cargo" => {
            if let Some(r) = tools.iter().find(|x| x.id == "rustup") {
                out.extend(r.installs.iter().filter_map(|i| i.exe.clone()));
            }
        }
        _ => {}
    }
    out.retain(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) && p.is_file());
    out
}

fn ikona_nastroje(tool_id: &str) -> Option<Ikona> {
    if let Some(c) = IKONY
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|m| m.get(tool_id))
    {
        return c.clone();
    }
    // Jen z cache detekce: UI posílá id nástroje, cesta je vždy naše.
    let tools = stav().detekce.as_ref()?.tools.clone();
    let t = tools.iter().find(|t| t.id == tool_id)?;
    let pf86 = proc_env("ProgramFiles(x86)");
    // Jen PE zdroje (LoadLibraryEx jako data, nic se nespouští). Záložní
    // cesta přes shell v `icon::extract` by souboru bez ikony vrátila
    // obecné „okno programu" — to je horší než ikona kategorie.
    let ikona = kandidati_ikony(&tools, t, &pf86)
        .iter()
        .find_map(|p| {
            win_sys::icon::extract_pe(&p.to_string_lossy())
                .filter(|i| !win_sys::icon::je_genericka(i))
        })
        .map(|i| Ikona {
            w: i.w,
            h: i.h,
            rgba: i.rgba,
        });
    IKONY
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(tool_id.to_string(), ikona.clone());
    ikona
}

// ─────────────────────────── Tauri příkazy ───────────────────────────

/// Ikona nástroje (RGBA jako u `query_icon`); `null` = soubor ikonu nemá.
#[tauri::command]
pub async fn query_devtool_icon(tool_id: String) -> Result<Option<Ikona>, String> {
    super::v_poolu(move || ikona_nastroje(&tool_id)).await
}

/// Detekce (bez sítě). `force` = znovu prohledat; jinak z cache.
#[tauri::command]
pub async fn query_devtools(force: Option<bool>) -> Result<DevToolsDto, String> {
    let force = force.unwrap_or(false);
    super::v_poolu(move || dotaz(force)).await
}

/// Kontrola aktualizací (síť). Bez `force` platí výsledek hodinu.
#[tauri::command]
pub async fn check_devtool_updates(force: Option<bool>) -> Result<DevToolsDto, String> {
    let force = force.unwrap_or(false);
    super::v_poolu(move || kontrola(force)).await
}

/// Aktualizační příkaz pro instalaci; `null` = WinSent ho nespouští.
/// `scope`: "install" (výchozí) = tahle instalace, "packages" = balíčky,
/// které spravuje (zastaralé zjistí na síti, jen na kliknutí),
/// "installs" = všechny instalace nástroje, které to potřebují.
#[tauri::command]
pub async fn devtool_update_command(
    tool_id: String,
    install_key: String,
    scope: Option<String>,
) -> Result<Option<DevCommand>, String> {
    super::v_poolu(move || {
        let rozsah = Rozsah::z_textu(scope.as_deref())?;
        Ok(sestav_beh(&tool_id, &install_key, rozsah, true)?.map(|b| b.ukaz))
    })
    .await?
}

/// Po příkazu v konzoli nástroje: znovu najít nástroje a znovu ověřit
/// verze těch, kterých se příkaz mohl dotknout (a jen jich).
#[tauri::command]
pub async fn devtool_refresh(tool_ids: Vec<String>) -> Result<DevToolsDto, String> {
    super::v_poolu(move || obnov(&tool_ids)).await
}

/// Sestavený příkaz smí běžet jen tehdy, když je to přesně ten, který
/// uživatel v konzoli viděl. Mezi otevřením konzole a kliknutím na
/// Spustit se cache může změnit (kontrola, obnovení, aktualizace jiného
/// nástroje) a z `winget upgrade` by se potichu stalo něco jiného.
fn beh_ke_spusteni(
    tool_id: &str,
    install_key: &str,
    videny: &str,
    rozsah: Rozsah,
) -> Result<Sestaveno, String> {
    let b = sestav_beh(tool_id, install_key, rozsah, false)?
        .ok_or("Pro tenhle nástroj WinSent aktualizaci nespouští")?;
    if b.ukaz.display != videny {
        return Err("Příkaz se mezitím změnil — otevři konzoli znovu.".into());
    }
    Ok(b)
}

/// Spustí aktualizační příkaz (znovu sestavený tady, ne převzatý z UI).
/// `display` = příkaz, jak ho UI ukázalo; jen se porovná, nikdy nespouští.
#[tauri::command]
pub async fn devtool_run(
    app: tauri::AppHandle,
    tool_id: String,
    install_key: String,
    display: String,
    scope: Option<String>,
) -> Result<u32, String> {
    super::v_poolu(move || {
        let rozsah = Rozsah::z_textu(scope.as_deref())?;
        let b = beh_ke_spusteni(&tool_id, &install_key, &display, rozsah)?;
        let plan = plan_behu(&dotaz(false).tools, &tool_id, rozsah, b);
        spust_plan(plan, odesilatel(app))
    })
    .await?
}

/// Kde poběží ručně napsaný příkaz a pod čím bude v historii: konzole
/// nástroje → profil uživatele, konzole projektu → kořen projektu
/// z cache. Cesta z UI nikdy — UI posílá jen klíče, které vydal hostitel.
fn slozka_textu(
    tool_id: Option<&str>,
    install_key: Option<&str>,
    project_id: Option<&str>,
) -> Result<(PathBuf, historie::Popis), String> {
    let popis = |nazev: String, misto: String| historie::Popis {
        druh: "command",
        nazev,
        misto: Some(misto),
        prikazy: Vec::new(),
    };
    match (tool_id, install_key, project_id) {
        (_, _, Some(p)) => {
            let (root, _) = projekty::koren_projektu(p)?;
            let jm = root
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let misto = zobraz_cestu(&root);
            Ok((root, popis(format!("projekt {jm}"), misto)))
        }
        (Some(t), Some(k), None) => {
            // Konzole musí patřit nástroji, který hostitel zná. Instalace
            // mezitím zmizet mohla (právě se tu odinstalovala).
            let d = detekce(false);
            let i = d
                .tools
                .iter()
                .find(|x| x.id == t)
                .and_then(|x| Some((x, x.installs.iter().find(|i| i.key == k)?)));
            let profil = proc_env("USERPROFILE");
            if let Some((x, i)) = i {
                return Ok((profil, popis(nazev_instalace(x, i), i.path.clone())));
            }
            let znamy = KATALOG
                .iter()
                .find(|x| x.id == t)
                .ok_or("Neznámý nástroj")?;
            let misto = zobraz_cestu(&profil);
            Ok((profil, popis(znamy.nazev.to_string(), misto)))
        }
        _ => Err("Konzole nepatří žádnému nástroji ani projektu".into()),
    }
}

/// Spustí řádek, který uživatel napsal do konzole (nebo nechal
/// předvyplněný úklidový příkaz projektu): `cmd.exe /d /s /c <text>` pod
/// jeho účtem, bez zvyšování práv, bez okna, ve stejném Job objectu
/// a se stejným výstupem jako aktualizace. Text i výstup jdou do historie.
/// `cleanup` = jde o nezměněný úklidový příkaz (jen štítek v historii).
#[tauri::command]
pub async fn devtool_run_text(
    app: tauri::AppHandle,
    tool_id: Option<String>,
    install_key: Option<String>,
    project_id: Option<String>,
    text: String,
    cleanup: Option<bool>,
) -> Result<u32, String> {
    super::v_poolu(move || {
        let (cwd, mut popis) = slozka_textu(
            tool_id.as_deref(),
            install_key.as_deref(),
            project_id.as_deref(),
        )?;
        if !cwd.is_dir() {
            return Err("Pracovní složka konzole neexistuje".into());
        }
        if cleanup.unwrap_or(false) {
            popis.druh = "cleanup";
        }
        spust_text(&text, &cwd, popis, odesilatel(app))
    })
    .await?
}

/// Otevře Visual Studio Installer — jediná cesta, kterou WinSent pro
/// Build Tools nabízí: umí je aktualizovat i odebrat a řekne, co mu brání.
/// Vrací upozornění, když nástroje VS právě běží (instalátor by skončil
/// chybou 0x80131500 a zámek sám nepojmenuje).
#[tauri::command]
pub async fn devtool_open_vs_installer() -> Result<Option<String>, String> {
    super::v_poolu(|| {
        let exe =
            proc_env("ProgramFiles(x86)").join(r"Microsoft Visual Studio\Installer\setup.exe");
        if !exe.is_file() {
            return Err("Visual Studio Installer se na obvyklém místě nenašel".to_string());
        }
        let env = Prostredi::nacti();
        let d = detekce(false);
        let procesy = straz::bezici();
        let zprava = d
            .tools
            .iter()
            .filter(|t| t.id == "msvc")
            .flat_map(|t| t.installs.iter().map(move |i| (t, i)))
            .filter_map(|(t, i)| straz::hlidat_pro(t, i, &env))
            .find_map(|h| {
                let z = straz::zamykajici(&h, &procesy);
                (!z.is_empty()).then(|| {
                    format!(
                        "Než v instalátoru spustíš aktualizaci: soubory teď používá {}. {}.",
                        straz::vypis(&z),
                        h.rada
                    )
                })
            });
        crate::launch::spust(&exe.to_string_lossy(), exe.parent())?;
        Ok(zprava)
    })
    .await?
}

fn odesilatel(app: tauri::AppHandle) -> Odesilatel {
    Arc::new(move |u| {
        use tauri::Emitter;
        let _ = match u {
            Udalost::Radek(r) => app.emit("devtool-output", r),
            Udalost::Konec(k) => app.emit("devtool-exit", k),
        };
    })
}

/// Odpověď do běžícího příkazu (řádek + Enter).
#[tauri::command]
pub async fn devtool_stdin(run_id: u32, text: String) -> Result<(), String> {
    super::v_poolu(move || posli_stdin(run_id, &text)).await?
}

/// Zastaví běžící příkaz i s potomky.
#[tauri::command]
pub async fn devtool_stop(run_id: u32) -> Result<(), String> {
    super::v_poolu(move || zastav(run_id)).await?
}

#[cfg(test)]
mod tests {
    use super::beh::{MAX_BEHU, MAX_DELKA_PRIKAZU};
    use super::*;

    /// Seznam běhů je společný a testy zkoušejí i jeho strop.
    static ZAMEK_KONZOLE: Mutex<()> = Mutex::new(());


    // Skutečný výstup `winget list` (zkrácený, winget 1.30, anglická hlavička).
    const WINGET_EN: &str = "\r   - \r   \\ \r                                                                                                                        \rName                                            Id                                                      Version        Available Source\r\n------------------------------------------------------------------------------------------------------------------------------------\r\nAdoptOpenJDK JDK with Hotspot 15.0.2+7 (x64)    AdoptOpenJDK.OpenJDK.15                                 15.0.2.7                 winget\r\nBattle.net                                      Blizzard.BattleNet                                      Unknown        2.0.0.4232 winget\r\nEclipse Temurin JDK with Hotspot 17.0.8+7 (x64) ARP\\Machine\\X64\\{98C36A01-9BF9-4C90-B9B6-CEBD03F99972}   17.0.8.7\r\nGit                                             Git.Git                                                 2.34.1         2.56.1.2   winget\r\nInstalační program aplikací                     Microsoft.AppInstaller                                  1.30.320.0               winget\r\nJava 8 Update 503 (64-bit)                      Oracle.JavaRuntimeEnvironment                           8.0.5030.1     8.0.5130.4 winget\r\nRustup: the Rust toolchain installer            Rustlang.Rustup                                         1.29.0         1.29.3     winget\r\nVisual Studio Build Tools 2022                  Microsoft.VisualStudio.2022.BuildTools                  17.14.35       17.14.46   winget\r\nNěco starého                                    Vendor.Old                                              < 1.2.0        1.3.0      winget\r\n";

    // Česká hlavička (víceslovné „K dispozici“) a winget upgrade se dvěma tabulkami.
    const WINGET_CS: &str = "Název      ID           Verze  K dispozici Zdroj\n--------------------------------------------------\nGit        Git.Git      2.45.1 2.47.1      winget\nNode.js    OpenJS.NodeJS.LTS 20.10.0 20.18.1 winget\n2 upgrades available.\n\nThe following packages have an upgrade available, but require explicit targeting for upgrade:\nNázev      ID           Verze  K dispozici Zdroj\n--------------------------------------------------\nDiscord    Discord.Discord 1.0.9 1.0.9170 winget\n";

    #[test]
    fn winget_tabulka_anglicky() {
        let r = parse_winget(WINGET_EN);
        let git = r.iter().find(|x| x.id == "Git.Git").unwrap();
        assert_eq!(git.verze, "2.34.1");
        assert_eq!(git.dostupna.as_deref(), Some("2.56.1.2"));
        assert_eq!(git.zdroj.as_deref(), Some("winget"));
        let jdk = r
            .iter()
            .find(|x| x.id == "AdoptOpenJDK.OpenJDK.15")
            .unwrap();
        assert_eq!(
            (jdk.verze.as_str(), jdk.dostupna.as_deref()),
            ("15.0.2.7", None)
        );
        let arp = r.iter().find(|x| x.id.starts_with("ARP\\")).unwrap();
        assert_eq!(
            (arp.verze.as_str(), arp.zdroj.as_deref()),
            ("17.0.8.7", None)
        );
        assert!(!platne_id(&arp.id), "ARP ID se do příkazu nesmí dostat");
        let ai = r.iter().find(|x| x.id == "Microsoft.AppInstaller").unwrap();
        assert_eq!(ai.nazev, "Instalační program aplikací");
        let old = r.iter().find(|x| x.id == "Vendor.Old").unwrap();
        assert_eq!(
            (old.verze.as_str(), old.dostupna.as_deref()),
            ("< 1.2.0", Some("1.3.0"))
        );
        let bn = r.iter().find(|x| x.id == "Blizzard.BattleNet").unwrap();
        assert_eq!(bn.verze, "Unknown");
        assert_eq!(r.len(), 9);
    }

    #[test]
    fn winget_tabulka_cesky_a_dve_tabulky() {
        let r = parse_winget(WINGET_CS);
        let ids: Vec<&str> = r.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(ids, ["Git.Git", "OpenJS.NodeJS.LTS", "Discord.Discord"]);
        assert_eq!(r[1].dostupna.as_deref(), Some("20.18.1"));
    }

    #[test]
    fn rustup_check_novy_i_stary_format() {
        // rustup 1.29 (skutečný výstup z tohohle stroje).
        let m = parse_rustup_check(
            "stable-x86_64-pc-windows-msvc - update available: 1.97.0 (2d8144b78 2026-07-07) -> 1.100.1 (20ddd0171 2026-11-25)\n",
        );
        assert_eq!(
            m["stable-x86_64-pc-windows-msvc"],
            RustupRadek {
                cur: Some("1.97.0".into()),
                latest: Some("1.100.1".into()),
                aktualizace: true
            }
        );
        // rustup 1.27.
        let m = parse_rustup_check(
            "stable-x86_64-pc-windows-msvc - Update available : 1.82.0 (f6e511eec 2024-10-15) -> 1.83.0 (90b35a623 2024-11-26)\nnightly-x86_64-pc-windows-msvc - Up to date : 1.85.0-nightly (5e1440ae5 2024-12-01)\nrustup - Up to date : 1.27.1\n",
        );
        assert_eq!(
            m["stable-x86_64-pc-windows-msvc"].latest.as_deref(),
            Some("1.83.0")
        );
        assert_eq!(
            m["nightly-x86_64-pc-windows-msvc"].latest.as_deref(),
            Some("1.85.0-nightly")
        );
        assert!(!m["nightly-x86_64-pc-windows-msvc"].aktualizace);
        assert_eq!(m["rustup"].cur.as_deref(), Some("1.27.1"));
        assert!(!m["rustup"].aktualizace);

        // Nightly a beta: číslo se nemění, rozhoduje „update available“.
        let m = parse_rustup_check(
            "nightly-x86_64-pc-windows-msvc - update available: 1.86.0-nightly (a1b2c3d4e 2025-01-01) -> 1.86.0-nightly (f5e6d7c8b 2025-01-15)\nbeta-x86_64-pc-windows-msvc - update available: 1.87.0-beta.3 (1111111 2025-02-01) -> 1.87.0-beta.5 (2222222 2025-02-10)\n",
        );
        let n = &m["nightly-x86_64-pc-windows-msvc"];
        assert!(n.aktualizace);
        assert_eq!(
            n.latest.as_deref(),
            Some("1.86.0-nightly (f5e6d7c8b 2025-01-15)")
        );
        let info = podle_rustupu(Some("1.86.0-nightly"), n);
        assert!(
            info.outdated,
            "nightly se stejným číslem je pořád zastaralý"
        );
        let b = podle_rustupu(Some("1.87.0-beta.3"), &m["beta-x86_64-pc-windows-msvc"]);
        assert!(b.outdated);
        assert_eq!(b.latest.as_deref(), Some("1.87.0-beta.5"));

        // Po `rustup update`, který nedoběhl úplně (skutečný výstup z tohohle
        // stroje): toolchain už je 1.100.1, rustup ale nezapsal otisk
        // manifestu a hlásí „update available“ se stejnou verzí, commitem
        // i datem. To aktualizace není — Cargo i Rust jsou aktuální.
        let m = parse_rustup_check(
            "stable-x86_64-pc-windows-msvc - update available: 1.100.1 (20ddd0171 2026-11-25) -> 1.100.1 (20ddd0171 2026-11-25)\n",
        );
        let r = &m["stable-x86_64-pc-windows-msvc"];
        assert!(!r.aktualizace);
        let info = podle_rustupu(Some("1.100.1"), r);
        assert!(!info.outdated);
        assert_eq!(info.latest.as_deref(), Some("1.100.1"));
    }

    #[test]
    fn choco_outdated() {
        let m = parse_choco_outdated(
            "Chocolatey v2.2.2\ngit|2.45.1|2.47.1|false\nnodejs-lts|20.10.0|22.12.0|true\n\n2 packages outdated.\n",
        );
        assert_eq!(m.len(), 2);
        assert_eq!(m["git"], ("2.45.1".into(), "2.47.1".into()));
        assert_eq!(m["nodejs-lts"].1, "22.12.0");
    }

    #[test]
    fn scoop_status_tabulka_a_stary_format() {
        let novy = "WARN  Scoop out of date. Run 'scoop update' to get the latest changes.\n\nName    Installed Version Latest Version   Missing Dependencies Info\n----    ----------------- --------------   -------------------- ----\ngit     2.45.1.windows.1  2.47.1.windows.1\nnodejs  22.2.0            23.4.0\n7zip    24.08             24.09                                 Held package\n";
        let st = parse_scoop_status(novy);
        assert!(st.scoop_zastaraly);
        assert_eq!(
            st.aplikace["git"],
            ("2.45.1.windows.1".into(), "2.47.1.windows.1".into())
        );
        assert_eq!(st.aplikace["nodejs"].1, "23.4.0");
        assert_eq!(st.aplikace["7zip"].1, "24.09");
        let stary = "Scoop is up to date.\nUpdates are available for:\n    git: 2.45.1 -> 2.47.1\n";
        let st = parse_scoop_status(stary);
        assert!(!st.scoop_zastaraly);
        assert_eq!(st.aplikace["git"].1, "2.47.1");
        assert!(
            parse_scoop_status("Scoop is up to date.\nEverything is ok!\n")
                .aplikace
                .is_empty()
        );
    }

    #[test]
    fn npm_view_a_pip_index() {
        // npm 10.2 na tomhle stroji: `npm view npm@latest version engines.node --json`.
        assert_eq!(
            parse_npm_view(
                "{\n  \"version\": \"12.2.3\",\n  \"engines.node\": \"^22.22.2 || ^24.15.0 || >=26.0.0\"\n}\n"
            ),
            Some(NpmVydani {
                verze: "12.2.3".into(),
                engines: Some("^22.22.2 || ^24.15.0 || >=26.0.0".into()),
            })
        );
        // Balík bez enginů: jen řetězec.
        assert_eq!(
            parse_npm_view("\"1.22.22\"\n").map(|n| n.engines),
            Some(None)
        );
        assert_eq!(parse_npm_view("\n"), None);
        assert_eq!(parse_npm_view("npm ERR! 404\n"), None);
        let pip = "pip (24.3.1)\nAvailable versions: 24.3.1, 24.3, 24.2, 24.1.2\n  INSTALLED: 24.0\n  LATEST:    24.3.1\n";
        assert_eq!(parse_pip_index(pip).as_deref(), Some("24.3.1"));
        assert_eq!(
            parse_pip_index("pip (23.1)\nAvailable versions: 23.1\n").as_deref(),
            Some("23.1")
        );
    }

    #[test]
    fn verze_z_vystupu_version() {
        let p = |s: &str| najdi_verzi(s);
        assert_eq!(
            p("git version 2.34.1.windows.1").as_deref(),
            Some("2.34.1.windows.1")
        );
        assert_eq!(p("v21.0.0").as_deref(), Some("21.0.0"));
        assert_eq!(
            p("go version go1.23.4 windows/amd64").as_deref(),
            Some("1.23.4")
        );
        assert_eq!(
            p("java version \"21.0.2\" 2024-01-16 LTS").as_deref(),
            Some("21.0.2")
        );
        assert_eq!(
            p("cargo 1.97.0 (c980f4866 2026-06-30)").as_deref(),
            Some("1.97.0")
        );
        assert_eq!(
            p("rustup 1.29.0 (28d1352db 2026-03-05)\ninfo: This is the version for the rustup toolchain manager").as_deref(),
            Some("1.29.0")
        );
        assert_eq!(
            p("gcc.exe (Rev2, Built by MSYS2 project) 14.2.0\nCopyright").as_deref(),
            Some("14.2.0")
        );
        assert_eq!(
            p("Docker version 27.3.1, build ce12230").as_deref(),
            Some("27.3.1")
        );
        assert_eq!(p("Python 3.12.4").as_deref(), Some("3.12.4"));
        assert_eq!(
            p("Current Scoop version:\nv0.5.2 - Released at 2024-07-26").as_deref(),
            Some("0.5.2")
        );
        assert_eq!(
            p("Verze WSL: 2.3.26.0\nVerze jádra: 5.15").as_deref(),
            Some("2.3.26.0")
        );
        assert_eq!(p("6b7a6c5f (HEAD -> master)"), None);
        assert_eq!(
            p("openjdk version \"1.8.0_503\"").as_deref(),
            Some("1.8.0_503")
        );
    }

    #[test]
    fn porovnani_verzi() {
        use std::cmp::Ordering::*;
        assert_eq!(porovnej("9.6.1", "12.2.3"), Less);
        assert_eq!(porovnej("2.34.1.windows.1", "2.47.1.windows.1"), Less);
        assert_eq!(porovnej("2.47.1.windows.2", "2.47.1.windows.1"), Greater);
        assert_eq!(porovnej("v21.0.0", "21.0.0"), Equal);
        assert_eq!(porovnej("1.97.0", "1.100.1"), Less);
        assert_eq!(porovnej("1.85.0-nightly", "1.85.0"), Equal);
        assert_eq!(porovnej("17.14.35", "17.14.46"), Less);
        assert_eq!(porovnej("1.2", "1.2.0"), Equal);
        assert_eq!(cisla("1.8.0_503"), vec![8, 0, 503]);
        assert!(verze_sedi("17.0.8.7", "17.0.8"));
        assert!(verze_sedi("2.34.1", "2.34.1.windows.1"));
        assert!(!verze_sedi("8.0.404", "8.0.100"));
        assert!(!verze_sedi("Unknown", "1.0"));
    }

    #[test]
    fn dotnet_vswhere_java_rust_soubory() {
        let s = cti_dotnet_seznam(
            "8.0.404 [C:\\Program Files\\dotnet\\sdk]\n9.0.101 [C:\\Program Files\\dotnet\\sdk]\n",
        );
        assert_eq!(s.len(), 2);
        assert_eq!(s[1].1, "9.0.101");
        assert_eq!(
            s[1].2,
            PathBuf::from(r"C:\Program Files\dotnet\sdk\9.0.101")
        );
        let r = cti_dotnet_seznam(
            "Microsoft.NETCore.App 6.0.36 [C:\\Program Files\\dotnet\\shared\\Microsoft.NETCore.App]\n",
        );
        assert_eq!(
            (r[0].0.as_str(), r[0].1.as_str()),
            ("Microsoft.NETCore.App", "6.0.36")
        );

        let vs = cti_vswhere(
            r#"[{"instanceId":"583f7655","installationPath":"C:\\Program Files (x86)\\Microsoft Visual Studio\\2022\\BuildTools","installationVersion":"17.14.37411.7","isPrerelease":false,"displayName":"Visual Studio Build Tools 2022","catalog":{"productDisplayVersion":"17.14.35 (June 2026)"}}]"#,
        );
        assert_eq!(vs.len(), 1);
        assert_eq!(vs[0].0, "583f7655");
        assert_eq!(vs[0].2.as_deref(), Some("17.14.35"));

        let (v, i) = cti_release("IMPLEMENTOR=\"Eclipse Adoptium\"\nJAVA_VERSION=\"17.0.8\"\n");
        assert_eq!(
            (v.as_deref(), i.as_deref()),
            (Some("17.0.8"), Some("Eclipse Adoptium"))
        );
        assert_eq!(
            cti_java_home("Property settings:\n    java.home = C:\\Program Files\\Java\\jdk-21\n    java.version = 21.0.2\n"),
            Some(PathBuf::from(r"C:\Program Files\Java\jdk-21"))
        );
        assert_eq!(
            cti_vychozi_toolchain(
                "version = \"12\"\ndefault_toolchain = \"stable-x86_64-pc-windows-msvc\"\n"
            )
            .as_deref(),
            Some("stable-x86_64-pc-windows-msvc")
        );
        let idx = parse_node_index(
            r#"[{"version":"v27.0.0-alpha.0.3.0","npm":"12.2.3","lts":false},{"version":"v23.4.0","npm":"10.9.2","lts":false},{"version":"v22.12.0","npm":"10.9.0","lts":"Jod"},{"version":"v21.7.3","lts":false}]"#,
        );
        // Předběžné vydání vynechané.
        assert_eq!(idx[0].verze, "23.4.0");
        assert_eq!(
            idx[1],
            NodeVydani {
                verze: "22.12.0".into(),
                lts: Some("Jod".into()),
                npm: Some("10.9.0".into())
            }
        );
        assert_eq!(idx[0].lts, None);
        assert_eq!(idx[2].npm, None);
    }

    #[test]
    fn rozbaleni_promennych() {
        let h = |n: &str| match n {
            "NVM_HOME" => Some("%APPDATA%\\nvm".to_string()),
            "APPDATA" => Some(r"C:\Users\X\AppData\Roaming".to_string()),
            _ => None,
        };
        assert_eq!(
            rozbal("%NVM_HOME%;%NEZNAMA%;100%", &h),
            r"C:\Users\X\AppData\Roaming\nvm;%NEZNAMA%;100%"
        );
    }

    #[test]
    fn ansi_a_prepisovani_radku() {
        assert_eq!(
            ocisti_radek("\u{1b}[32madded\u{1b}[0m 1 package").as_deref(),
            Some("added 1 package")
        );
        assert_eq!(
            ocisti_radek("  ▒▒▒  1 MB / 9 MB\r  ███  9 MB / 9 MB\r").as_deref(),
            Some("  ███  9 MB / 9 MB")
        );
        assert_eq!(ocisti_radek("\r   - \r   \\ \r          \r"), None);
        assert_eq!(ocisti_radek("ab\u{8}c").as_deref(), Some("ac"));
        assert_eq!(
            ocisti_radek("\u{1b}]0;titulek\u{7}text").as_deref(),
            Some("text")
        );
        assert_eq!(ocisti_radek("").as_deref(), Some(""));
        assert!(vypada_jako_otazka(
            "Do you agree to all the source agreements terms?\n[Y] Yes  [N] No: "
        ));
        assert!(vypada_jako_otazka("Proceed (Y/n)? "));
        assert!(!vypada_jako_otazka("  ███  9 MB / 30 MB"));
        let mut s = Skladac::novy();
        assert_eq!(s.pridej(b"jedna\r\ndva"), vec!["jedna".to_string()]);
        assert_eq!(s.pridej(b"\n"), vec!["dva".to_string()]);
        // UTF-8 rozdělené mezi dva bloky se nesmí rozbít.
        let t = "příliš".as_bytes();
        assert!(s.pridej(&t[..2]).is_empty());
        assert_eq!(
            s.pridej(&[&t[2..], b"\n"].concat()),
            vec!["příliš".to_string()]
        );
    }

    #[test]
    fn dekodovani_utf16_z_wsl() {
        let u: Vec<u8> = "WSL version: 2.3.26.0\r\n"
            .encode_utf16()
            .flat_map(|c| c.to_le_bytes())
            .collect();
        assert_eq!(dekoduj(&u).trim(), "WSL version: 2.3.26.0");
        assert_eq!(dekoduj("žluťoučký".as_bytes()), "žluťoučký");
    }

    pub(super) fn inst(key: &str, exe: &str, source: Option<&str>, version: Option<&str>) -> DevInstall {
        DevInstall {
            key: key.into(),
            version: version.map(str::to_string),
            path: exe.into(),
            active: true,
            source: source.map(str::to_string),
            usage: vec![],
            update: None,
            path_pos: None,
            path_dir: None,
            update_all: false,
            problem: None,
            uninstall: None,
            arp_odinst: None,
            arp_stav: Default::default(),
            winget_nazev: None,
            oprava_npm: None,
            npm_prefix: None,
            nvm_symlink: false,
            arp: None,
            exe: Some(PathBuf::from(exe)),
            root: PathBuf::from(exe).parent().unwrap().to_path_buf(),
        }
    }

    /// engines.node skutečných vydání npm, která testy nabízejí.
    fn engines_npm() -> HashMap<String, Option<String>> {
        [
            ("6.14.18", "6 >=6.2.0 || 8 || >=9.3.0"),
            ("10.5.0", "^18.17.0 || >=20.5.0"),
            ("10.8.2", "^18.17.0 || >=20.5.0"),
        ]
        .into_iter()
        .map(|(v, e)| (v.to_string(), Some(e.to_string())))
        .collect()
    }

    pub(super) fn nastroj(id: &str, installs: Vec<DevInstall>) -> DevTool {
        DevTool {
            id: id.into(),
            category: "pm".into(),
            name: id.into(),
            installs,
        }
    }

    pub(super) fn vzorove_nastroje() -> Vec<DevTool> {
        vec![
            nastroj(
                "winget",
                vec![inst(
                    "w",
                    r"C:\Users\X\AppData\Local\Microsoft\WindowsApps\winget.exe",
                    Some("Microsoft Store"),
                    Some("1.30.320"),
                )],
            ),
            nastroj(
                "scoop",
                vec![inst(
                    "s",
                    r"C:\Users\X\scoop\shims\scoop.cmd",
                    Some("scoop:scoop"),
                    Some("0.5.2"),
                )],
            ),
            nastroj(
                "choco",
                vec![inst(
                    "c",
                    r"C:\ProgramData\chocolatey\bin\choco.exe",
                    Some("choco:chocolatey"),
                    Some("2.2.2"),
                )],
            ),
            nastroj(
                "rustup",
                vec![inst(
                    "r",
                    r"C:\Users\X\.cargo\bin\rustup.exe",
                    Some("rustup"),
                    Some("1.29.0"),
                )],
            ),
            nastroj(
                "npm",
                vec![{
                    let mut n = inst(
                        "n",
                        r"C:\Program Files\nodejs\npm.cmd",
                        Some("installer"),
                        Some("9.6.1"),
                    );
                    // Verzi do příkazu dává jen kontrola.
                    n.update = Some(UpdateInfo {
                        latest: Some("10.5.0".into()),
                        outdated: true,
                        command: None,
                        note: None,
                    });
                    n
                }],
            ),
            nastroj(
                "git",
                vec![
                    inst(
                        "g1",
                        r"C:\Program Files\Git\cmd\git.exe",
                        Some("winget:Git.Git"),
                        Some("2.34.1.windows.1"),
                    ),
                    inst(
                        "g2",
                        r"C:\Tools\Git\cmd\git.exe",
                        Some("standalone"),
                        Some("2.30.0.windows.1"),
                    ),
                    // Podvržené „ID“: mezera, ampersand, přepínač.
                    inst(
                        "g3",
                        r"C:\X\git.exe",
                        Some("winget:Git.Git & calc"),
                        Some("2.1.0"),
                    ),
                    inst(
                        "g4",
                        r"C:\Y\git.exe",
                        Some("winget:--override"),
                        Some("2.1.0"),
                    ),
                    inst("g5", r"C:\Z\git.exe", Some("scoop:git;calc"), Some("2.1.0")),
                ],
            ),
            nastroj(
                "pip",
                vec![inst(
                    "p",
                    r"C:\Python312\python.exe",
                    Some("installer"),
                    Some("24.0"),
                )],
            ),
            nastroj(
                "node",
                vec![inst(
                    "nd",
                    r"C:\Program Files\nodejs\node.exe",
                    Some("nvm"),
                    Some("21.0.0"),
                )],
            ),
        ]
    }

    #[test]
    fn prikazy_jen_z_povoleneho_seznamu() {
        let tools = vzorove_nastroje();
        let p = |tid: &str, key: &str| {
            let t = tools.iter().find(|t| t.id == tid).unwrap();
            let i = t.installs.iter().find(|i| i.key == key).unwrap();
            sestav_prikaz(&tools, t, i).map(|c| c.argv)
        };
        let w = r"C:\Users\X\AppData\Local\Microsoft\WindowsApps\winget.exe";
        assert_eq!(
            p("git", "g1").unwrap(),
            [w, "upgrade", "--id", "Git.Git", "-e", "--source", "winget"]
        );
        assert_eq!(
            p("git", "g2").unwrap(),
            [r"C:\Tools\Git\cmd\git.exe", "update-git-for-windows"]
        );
        assert_eq!(
            p("git", "g3"),
            None,
            "ID s mezerou/& se nesmí dostat do příkazu"
        );
        assert_eq!(p("git", "g4"), None, "ID nesmí být přepínač");
        assert_eq!(p("git", "g5"), None);
        assert_eq!(
            p("scoop", "s").unwrap(),
            [r"C:\Users\X\scoop\shims\scoop.cmd", "update"]
        );
        assert_eq!(
            p("choco", "c").unwrap(),
            [
                r"C:\ProgramData\chocolatey\bin\choco.exe",
                "upgrade",
                "chocolatey",
                "-y"
            ]
        );
        assert_eq!(
            p("rustup", "r").unwrap(),
            [r"C:\Users\X\.cargo\bin\rustup.exe", "update"]
        );
        assert_eq!(
            p("npm", "n").unwrap(),
            [
                r"C:\Program Files\nodejs\npm.cmd",
                "install",
                "-g",
                "npm@10.5.0"
            ]
        );
        // Bez ověřené verze z kontroly (nebo s podvrženou) žádný příkaz.
        let mut tools2 = tools.clone();
        let n = &mut tools2.iter_mut().find(|t| t.id == "npm").unwrap().installs[0];
        n.update.as_mut().unwrap().latest = Some("latest".into());
        let t2 = tools2.iter().find(|t| t.id == "npm").unwrap();
        assert_eq!(sestav_prikaz(&tools2, t2, &t2.installs[0]), None);
        let n = &mut tools2.iter_mut().find(|t| t.id == "npm").unwrap().installs[0];
        n.update.as_mut().unwrap().latest = Some("10.5.0 && calc".into());
        let t2 = tools2.iter().find(|t| t.id == "npm").unwrap();
        assert_eq!(sestav_prikaz(&tools2, t2, &t2.installs[0]), None);
        let n = &mut tools2.iter_mut().find(|t| t.id == "npm").unwrap().installs[0];
        n.update = None;
        let t2 = tools2.iter().find(|t| t.id == "npm").unwrap();
        assert_eq!(sestav_prikaz(&tools2, t2, &t2.installs[0]), None);
        // pip neběží v profilu (python -m by vzal podstrčený pip.py z cwd).
        let tp = tools.iter().find(|t| t.id == "pip").unwrap();
        let cwd = sestav_prikaz(&tools, tp, &tp.installs[0])
            .unwrap()
            .cwd
            .unwrap();
        assert!(cwd.to_lowercase().ends_with(r"\system32"), "{cwd}");
        assert_eq!(
            p("pip", "p").unwrap(),
            [
                r"C:\Python312\python.exe",
                "-m",
                "pip",
                "install",
                "--upgrade",
                "pip"
            ]
        );
        assert_eq!(
            p("node", "nd"),
            None,
            "Node.js pod nvm WinSent neaktualizuje"
        );

        // Každý argument je buď pevná šablona, cesta ze skenu, nebo ověřené ID.
        let sablony: HashSet<&str> = [
            "upgrade",
            "--id",
            "-e",
            "--source",
            "winget",
            "update",
            "-y",
            "install",
            "-g",
            "-m",
            "pip",
            "--upgrade",
            "update-git-for-windows",
            "self-update",
        ]
        .into_iter()
        .collect();
        for t in &tools {
            for i in &t.installs {
                let Some(c) = sestav_prikaz(&tools, t, i) else {
                    continue;
                };
                let cesty: HashSet<String> = tools
                    .iter()
                    .flat_map(|t| &t.installs)
                    .filter_map(|i| i.exe.as_ref().map(|e| e.to_string_lossy().to_string()))
                    .collect();
                for a in &c.argv {
                    let balik_verze = a.split_once('@').is_some_and(|(b, v)| {
                        matches!(b, "npm" | "pnpm" | "yarn") && cista_verze(v)
                    });
                    assert!(
                        sablony.contains(a.as_str())
                            || cesty.contains(a)
                            || platne_id(a)
                            || balik_verze
                            || cista_verze(a),
                        "nepovolený argument {a:?} v {:?}",
                        c.argv
                    );
                }
                assert_eq!(c.display, zobraz_prikaz(&c.argv));
            }
        }
    }

    #[test]
    fn aktualizace_vzdy_prikazem() {
        let w = r"C:\Users\X\AppData\Local\Microsoft\WindowsApps\winget.exe";
        let s = |x: &[&str]| x.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        let s_upd = |mut i: DevInstall, latest: &str| {
            i.update = Some(UpdateInfo {
                latest: Some(latest.into()),
                outdated: true,
                command: None,
                note: None,
            });
            i
        };
        // nvm: nvm.exe v NVM_HOME, verze v podsložce.
        let home = std::env::temp_dir().join(format!("ws-nvm-test-{}", std::process::id()));
        std::fs::create_dir_all(home.join("v20.1.0")).unwrap();
        std::fs::write(home.join("nvm.exe"), b"").unwrap();
        let node_exe = home.join(r"v20.1.0\node.exe");
        let mut nvm_inst = inst(
            "nv",
            &node_exe.to_string_lossy(),
            Some("nvm"),
            Some("20.1.0"),
        );
        nvm_inst = s_upd(nvm_inst, "20.18.1");
        let tools = vec![
            nastroj(
                "winget",
                vec![inst(
                    "w",
                    w,
                    Some("winget:Microsoft.AppInstaller"),
                    Some("1.9"),
                )],
            ),
            nastroj(
                "node",
                vec![
                    nvm_inst,
                    inst(
                        "msi",
                        r"C:\Program Files\nodejs\node.exe",
                        Some("installer"),
                        Some("22.1.0"),
                    ),
                    inst(
                        "cur",
                        r"D:\node23\node.exe",
                        Some("standalone"),
                        Some("23.1.0"),
                    ),
                ],
            ),
            nastroj(
                "bun",
                vec![inst(
                    "b",
                    r"C:\Users\X\.bun\bin\bun.exe",
                    Some("standalone"),
                    Some("1.1.0"),
                )],
            ),
            nastroj(
                "deno",
                vec![inst(
                    "d",
                    r"C:\Users\X\.deno\bin\deno.exe",
                    Some("standalone"),
                    Some("2.0.0"),
                )],
            ),
            nastroj(
                "wsl",
                vec![inst(
                    "l",
                    r"C:\Program Files\WSL\wsl.exe",
                    Some("installer"),
                    Some("2.3.24.0"),
                )],
            ),
        ];
        let p = |tid: &str, key: &str| {
            let t = tools.iter().find(|t| t.id == tid).unwrap();
            let i = t.installs.iter().find(|i| i.key == key).unwrap();
            sestav_prikaz(&tools, t, i)
        };
        let nvm = p("node", "nv").unwrap();
        assert_eq!(
            nvm.argv,
            s(&[
                &home.join("nvm.exe").to_string_lossy(),
                "install",
                "20.18.1"
            ])
        );
        assert!(nvm.note.as_deref().unwrap().contains("nvm use 20.18.1"));
        assert_eq!(
            p("node", "msi").unwrap().argv,
            s(&[w, "install", "--id", "OpenJS.NodeJS.LTS", "-e", "--source", "winget"])
        );
        assert_eq!(
            p("node", "cur").unwrap().argv,
            s(&[w, "install", "--id", "OpenJS.NodeJS", "-e", "--source", "winget"])
        );
        assert_eq!(
            p("bun", "b").unwrap().argv,
            s(&[r"C:\Users\X\.bun\bin\bun.exe", "upgrade"])
        );
        assert_eq!(
            p("deno", "d").unwrap().argv,
            s(&[r"C:\Users\X\.deno\bin\deno.exe", "upgrade"])
        );
        assert_eq!(
            p("wsl", "l").unwrap().argv,
            s(&[r"C:\Program Files\WSL\wsl.exe", "--update"])
        );
        // Bez winget Node.js z instalátoru příkaz nemá (jen poznámku).
        let bez_wingetu: Vec<DevTool> =
            tools.iter().filter(|t| t.id != "winget").cloned().collect();
        let t = bez_wingetu.iter().find(|t| t.id == "node").unwrap();
        assert_eq!(sestav_prikaz(&bez_wingetu, t, &t.installs[1]), None);
        let _ = std::fs::remove_dir_all(&home);

        // Krátké jméno jen u aktivní instalace na PATH.
        let mut t2 = tools.clone();
        t2[0].installs[0].path_pos = Some(3);
        let argv = s(&[w, "upgrade", "--id", "Git.Git", "-e"]);
        assert_eq!(zobraz_kratce(&t2, &argv), "winget upgrade --id Git.Git -e");
        assert_eq!(
            zobraz_kratce(&tools, &argv),
            format!("{w} upgrade --id Git.Git -e")
        );
        t2[0].installs[0].active = false;
        assert!(zobraz_kratce(&t2, &argv).starts_with(w));
        // pip: na PATH je Scripts\pip.exe, spouští se python.exe — `python`
        // na PATH může být jiný interpret, takže plná cesta.
        let py = r"C:\Python313\python.exe";
        let mut pip = inst(
            "pp",
            r"C:\Python313\Scripts\pip.exe",
            Some("installer"),
            Some("24.0"),
        );
        pip.exe = Some(PathBuf::from(py));
        pip.path_pos = Some(1);
        let t3 = vec![nastroj("pip", vec![pip])];
        let argv = s(&[py, "-m", "pip", "install", "--upgrade", "numpy"]);
        assert!(zobraz_kratce(&t3, &argv).starts_with(py));

        assert_eq!(
            parse_github_tag(r#"{"tag_name":"bun-v1.1.38"}"#, "bun-v").as_deref(),
            Some("1.1.38")
        );
        assert_eq!(
            parse_github_tag(r#"{"tag_name":"v2.1.4"}"#, "v").as_deref(),
            Some("2.1.4")
        );
        assert_eq!(
            parse_github_tag(r#"{"tag_name":"2.3.26"}"#, "").as_deref(),
            Some("2.3.26")
        );
        assert_eq!(parse_github_tag(r#"{"tag_name":"nightly"}"#, ""), None);
    }

    #[test]
    fn winget_parovani_podle_aplikaci_a_funkci() {
        // CMake z MSI výrobce: winget ho zná pod jiným ID, než má katalog.
        let mut i = inst(
            "c",
            r"C:\Program Files\CMake\bin\cmake.exe",
            Some("installer"),
            Some("3.28.1"),
        );
        i.arp = Some(("CMake".into(), Some("3.28.1".into())));
        let mut dlouhy = inst(
            "l",
            r"C:\Program Files\LLVM\bin\clang.exe",
            Some("installer"),
            Some("18.1.8"),
        );
        dlouhy.arp = Some((
            "LLVM toolchain for Windows with a very long display name".into(),
            None,
        ));
        let tools = vec![nastroj("cmake", vec![i]), nastroj("llvm", vec![dlouhy])];
        let radky = vec![
            WingetRadek {
                nazev: "CMake".into(),
                id: "KitwareInc.CMake".into(),
                verze: "3.28.1".into(),
                dostupna: Some("3.31.2".into()),
                zdroj: Some("winget".into()),
            },
            WingetRadek {
                nazev: "LLVM toolchain for Windows with…".into(),
                id: "LLVMorg.LLVM".into(),
                verze: "18.1.8".into(),
                dostupna: None,
                zdroj: Some("winget".into()),
            },
            WingetRadek {
                nazev: "CMake".into(),
                id: "ARP\\Machine\\X64\\{1}".into(),
                verze: "3.28.1".into(),
                dostupna: None,
                zdroj: None,
            },
        ];
        let m = sparuj_winget(&tools, &radky);
        assert_eq!(
            m[&("cmake".to_string(), "c".to_string())].id,
            "KitwareInc.CMake"
        );
        assert_eq!(m[&("llvm".to_string(), "l".to_string())].id, "LLVMorg.LLVM");
        assert!(jmeno_winget_sedi("Git", "git") && !jmeno_winget_sedi("Gi…", "Git for Windows"));
    }

    fn prikaz_pro(tool: &str, klic: &str) -> Result<Option<DevCommand>, String> {
        Ok(sestav_beh(tool, klic, Rozsah::Instalace, false)?.map(|b| b.ukaz))
    }

    #[test]
    fn prikaz_jen_pro_znamy_klic_z_cache() {
        // Klíč i ID nástroje z UI jsou jen klíče do cache — cokoli jiného
        // skončí chybou, nikdy příkazem.
        let tools = vzorove_nastroje();
        stav().detekce = Some(DevToolsDto {
            tools,
            scanned_ts: 0,
        });
        assert!(prikaz_pro("git", "g1").unwrap().is_some());
        assert!(prikaz_pro("git", "g1 & calc").is_err());
        assert!(prikaz_pro("git; calc", "g1").is_err());
        assert!(prikaz_pro("git", r"C:\Windows\System32\calc.exe").is_err());

        // Spustí se jen příkaz, který uživatel viděl. Mezitím se zdroj Gitu
        // změnil (kontrola winget tentokrát selhala) → odmítnout.
        let videny = prikaz_pro("git", "g1").unwrap().unwrap().display;
        assert!(beh_ke_spusteni("git", "g1", &videny, Rozsah::Instalace).is_ok());
        stav()
            .detekce
            .as_mut()
            .unwrap()
            .tools
            .iter_mut()
            .find(|t| t.id == "git")
            .unwrap()
            .installs[0]
            .source = Some("installer".into());
        let novy = prikaz_pro("git", "g1").unwrap().unwrap().display;
        assert!(novy.ends_with("update-git-for-windows"), "{novy}");
        let e = beh_ke_spusteni("git", "g1", &videny, Rozsah::Instalace)
            .err()
            .unwrap();
        assert!(e.contains("změnil"), "{e}");
        assert!(beh_ke_spusteni("git", "g1", &novy, Rozsah::Instalace).is_ok());
        stav().detekce = None;
    }

    #[test]
    fn vyhodnoceni_kontroly() {
        let tools = vzorove_nastroje();
        let w = parse_winget(WINGET_EN);
        let v = Vysledky {
            winget: Some(Ok(w)),
            scoop: Some(Ok(ScoopStav {
                scoop_zastaraly: true,
                aplikace: HashMap::new(),
            })),
            choco: Some(Ok(parse_choco_outdated("chocolatey|2.2.2|2.4.1|false\n"))),
            rustup: Some(Ok(parse_rustup_check("rustup - Up to date : 1.29.0\n"))),
            npm: [(
                "npm",
                Ok(NpmVydani {
                    verze: "12.2.3".into(),
                    engines: Some("^22.22.2 || ^24.15.0 || >=26.0.0".into()),
                }),
            )]
            .into_iter()
            .collect(),
            npm_engines: engines_npm(),
            pip: [("p".to_string(), Ok("24.3.1".to_string()))]
                .into_iter()
                .collect(),
            git: Some(Ok("2.47.1.windows.1".into())),
            node: Some(Ok(parse_node_index(
                r#"[{"version":"v27.0.0-alpha.0.3.0","npm":"12.2.3","lts":false},{"version":"v23.4.0","npm":"10.9.2","lts":false},{"version":"v22.12.0","npm":"10.9.0","lts":"Jod"},{"version":"v21.7.3","npm":"10.5.0","lts":false}]"#,
            ))),
            github: HashMap::new(),
        };
        let m = vyhodnot(&tools, &v, None);
        let g = |t: &str, k: &str| m[&(t.to_string(), k.to_string())].clone();
        let git = g("git", "g1");
        assert!(git.info.outdated);
        assert_eq!(git.info.latest.as_deref(), Some("2.56.1.2"));
        assert_eq!(git.zdroj.as_deref(), Some("winget:Git.Git"));
        assert!(g("git", "g2").info.outdated, "standalone Git podle GitHubu");
        // npm 12 nepoběží na Node 21 → nejnovější kompatibilní je npm
        // přibalené k Node 21.7.3, ne 12.2.3.
        let npm = g("npm", "n");
        assert!(npm.info.outdated);
        assert_eq!(npm.info.latest.as_deref(), Some("10.5.0"));
        assert!(npm
            .info
            .note
            .as_deref()
            .unwrap()
            .contains("vyžaduje Node.js"));
        assert!(g("pip", "p").info.outdated);
        assert!(g("scoop", "s").info.outdated);
        assert_eq!(g("choco", "c").info.latest.as_deref(), Some("2.4.1"));
        // rustup spravovaný přes winget: rozhoduje winget (1.29.3), ne to,
        // co o sobě říká `rustup check` — jinak by se nabízely dvě cesty.
        let rustup = g("rustup", "r");
        assert!(rustup.info.outdated);
        assert_eq!(rustup.info.latest.as_deref(), Some("1.29.3"));
        let node = g("node", "nd");
        assert_eq!(node.info.latest.as_deref(), Some("21.7.3"));
        assert!(node.info.outdated);

        // Po aktualizaci (jiná verze v detekci) se „zastaralé“ přepočítá.
        let mut dto = DevToolsDto {
            tools: tools.clone(),
            scanned_ts: 0,
        };
        dto.tools
            .iter_mut()
            .find(|t| t.id == "npm")
            .unwrap()
            .installs[0]
            .version = Some("12.2.3".into());
        let s = sloz(&dto, Some(&m));
        let npm = &s.tools.iter().find(|t| t.id == "npm").unwrap().installs[0];
        assert!(!npm.update.as_ref().unwrap().outdated);
        assert!(npm
            .update
            .as_ref()
            .unwrap()
            .command
            .as_deref()
            .unwrap()
            .ends_with("install -g npm@10.5.0"));
        let node = &s.tools.iter().find(|t| t.id == "node").unwrap().installs[0];
        assert_eq!(node.update.as_ref().unwrap().command, None);
        assert!(node
            .update
            .as_ref()
            .unwrap()
            .note
            .as_deref()
            .unwrap()
            .contains("nvm"));
    }

    #[test]
    fn parovani_winget_java_a_dotnet() {
        let java = nastroj(
            "java",
            vec![
                inst(
                    "j21",
                    r"C:\Program Files\Java\jdk-21\bin\java.exe",
                    Some("installer"),
                    Some("21.0.2"),
                ),
                inst(
                    "j15",
                    r"C:\Program Files\AdoptOpenJDK\jdk-15.0.2.7-hotspot\bin\java.exe",
                    Some("installer"),
                    Some("15.0.2"),
                ),
                inst(
                    "j8",
                    r"C:\Program Files\Java\jre1.8.0_503\bin\java.exe",
                    Some("installer"),
                    Some("1.8.0_503"),
                ),
            ],
        );
        let dotnet = nastroj(
            "dotnet",
            vec![
                inst(
                    "core",
                    r"C:\Program Files\dotnet\shared\Microsoft.NETCore.App\6.0.36\x",
                    None,
                    Some("6.0.36"),
                ),
                inst(
                    "desk",
                    r"C:\Program Files\dotnet\shared\Microsoft.WindowsDesktop.App\6.0.36\x",
                    None,
                    Some("6.0.36"),
                ),
            ],
        );
        let radky = parse_winget(
            "Name  Id                                Version    Available  Source\n--------------------------------------------------------------\nA     AdoptOpenJDK.OpenJDK.15           15.0.2.7              winget\nB     Oracle.JavaRuntimeEnvironment     8.0.5030.1 8.0.5130.4 winget\nC     Microsoft.DotNet.DesktopRuntime.6 6.0.36     6.0.40     winget\n",
        );
        let m = sparuj_winget(&[java, dotnet], &radky);
        let id = |t: &str, k: &str| m.get(&(t.to_string(), k.to_string())).map(|r| r.id.clone());
        assert_eq!(
            id("java", "j15").as_deref(),
            Some("AdoptOpenJDK.OpenJDK.15")
        );
        assert_eq!(
            id("java", "j8").as_deref(),
            Some("Oracle.JavaRuntimeEnvironment")
        );
        assert_eq!(id("java", "j21"), None);
        assert_eq!(
            id("dotnet", "desk").as_deref(),
            Some("Microsoft.DotNet.DesktopRuntime.6")
        );
        assert_eq!(
            id("dotnet", "core"),
            None,
            "desktopové prostředí není NETCore"
        );
    }

    pub(super) fn kontext_testovy() -> KontextZdroje {
        KontextZdroje {
            scoop: vec![norm(Path::new(r"C:\Users\IVA\scoop"))],
            choco: norm(Path::new(r"C:\ProgramData\chocolatey")),
            choco_lib: PathBuf::from(r"C:\neexistuje\lib"),
            winget_balicky: norm(Path::new(
                r"C:\Users\IVA\AppData\Local\Microsoft\WinGet\Packages",
            )),
            cargo: norm(Path::new(r"C:\Users\IVA\.cargo")),
            rustup: norm(Path::new(r"C:\Users\IVA\.rustup")),
            nvm: None,
            npm_global: norm(Path::new(r"C:\Users\IVA\AppData\Roaming\npm")),
            windowsapps: norm(Path::new(
                r"C:\Users\IVA\AppData\Local\Microsoft\WindowsApps",
            )),
            arp: Vec::new(),
        }
    }

    #[test]
    fn zdroj_ze_skutecnych_cest() {
        let ctx = kontext_testovy();
        let zdroj = |id: &str, cesta: &str| {
            let d = KATALOG.iter().find(|d| d.id == id).unwrap();
            let p = PathBuf::from(cesta);
            let n = Nalez::novy(d.id, Some(p.clone()), p.clone(), koren(&p));
            urci_zdroj(d, &n, &ctx).0
        };
        assert_eq!(
            zdroj("git", r"C:\Users\IVA\scoop\apps\git\2.47.1\cmd\git.exe").as_deref(),
            Some("scoop:git")
        );
        assert_eq!(
            zdroj(
                "git",
                r"C:\ProgramData\chocolatey\lib\git\tools\cmd\git.exe"
            )
            .as_deref(),
            Some("choco:git")
        );
        assert_eq!(
            zdroj(
                "ninja",
                r"C:\Users\IVA\AppData\Local\Microsoft\WinGet\Packages\Ninja-build.Ninja_Microsoft.Winget.Source_8wekyb3d8bbwe\ninja.exe"
            )
            .as_deref(),
            Some("winget:Ninja-build.Ninja")
        );
        // Velikost písmen ID zůstává (winget ji zobrazuje).
        assert_eq!(
            zdroj(
                "node",
                r"C:\Users\IVA\scoop\apps\NodeJS-LTS\current\node.exe"
            )
            .as_deref(),
            Some("scoop:NodeJS-LTS")
        );
        // Scoop sám: shim bez .shim souboru.
        assert_eq!(
            zdroj("scoop", r"C:\Users\IVA\scoop\shims\scoop.cmd").as_deref(),
            Some("scoop:scoop")
        );
        // npm v aplikaci nodejs nepřebírá zdroj Node.js.
        let npm = zdroj("npm", r"C:\Users\IVA\scoop\apps\nodejs\current\npm.cmd");
        assert!(
            !npm.as_deref().unwrap_or("").starts_with("scoop"),
            "{npm:?}"
        );
        // pnpm jako vlastní aplikace scoopu svůj zdroj má.
        assert_eq!(
            zdroj("pnpm", r"C:\Users\IVA\scoop\apps\pnpm\current\pnpm.exe").as_deref(),
            Some("scoop:pnpm")
        );
    }

    #[test]
    fn rozsahy_verzi() {
        let s = |v: &str, r: &str| splnuje_semver(v, r);
        let npm12 = "^22.22.2 || ^24.15.0 || >=26.0.0";
        assert_eq!(s("14.16.1", npm12), Some(false));
        assert_eq!(s("21.0.0", npm12), Some(false));
        assert_eq!(s("22.22.2", npm12), Some(true));
        assert_eq!(s("22.12.0", npm12), Some(false));
        assert_eq!(s("24.15.1", npm12), Some(true));
        assert_eq!(s("27.0.0", npm12), Some(true));
        assert_eq!(s("16.0.0", ">=18"), Some(false));
        assert_eq!(s("18.12.0", ">= 18.12"), Some(true));
        assert_eq!(s("4.0.0", ">=4.0.0"), Some(true));
        assert_eq!(s("20.17.0", "^20.17.0 || >=22.9.0"), Some(true));
        assert_eq!(s("21.7.3", "^20.17.0 || >=22.9.0"), Some(false));
        assert_eq!(s("14.21.3", "14.x"), Some(true));
        assert_eq!(s("15.0.0", "14.x"), Some(false));
        assert_eq!(s("14.2.9", "~14.2.0"), Some(true));
        assert_eq!(s("14.3.0", "~14.2.0"), Some(false));
        assert_eq!(s("0.2.5", "^0.2.3"), Some(true));
        assert_eq!(s("0.3.0", "^0.2.3"), Some(false));
        assert_eq!(s("12.0.0", ">=10 <13"), Some(true));
        assert_eq!(s("13.0.0", ">=10 <13"), Some(false));
        assert_eq!(s("1.0.0", "1.0.0 - 2.0.0"), None, "rozpětí nehádat");
        assert_eq!(s("1.0.0", ">=1.0.0-rc.1"), None);

        let p = |v: &str, r: &str| splnuje_pep440(v, r);
        assert_eq!(p("3.12.1", ">=3.9"), Some(true));
        assert_eq!(p("2.7.18", ">=3.9"), Some(false));
        let stary = ">=2.7,!=3.0.*,!=3.1.*,!=3.2.*,!=3.3.*,!=3.4.*";
        assert_eq!(p("2.7.18", stary), Some(true));
        assert_eq!(p("3.4.10", stary), Some(false));
        assert_eq!(p("3.8.10", "~=3.8"), Some(true));
        assert_eq!(p("4.0", "~=3.8"), Some(false));
        assert_eq!(p("3.8", "@ cokoli"), None);
    }

    #[test]
    fn pip_z_pypi_jen_kompatibilni() {
        // Zkrácený tvar https://pypi.org/pypi/pip/json.
        let json = r#"{
            "info": {"version": "25.3", "requires_python": ">=3.9"},
            "releases": {
                "20.3.4": [{"requires_python": ">=2.7,!=3.0.*,!=3.1.*,!=3.2.*,!=3.3.*,!=3.4.*", "yanked": false}],
                "21.0": [{"requires_python": ">=3.6", "yanked": false}],
                "24.1b1": [{"requires_python": ">=3.8", "yanked": false}],
                "24.1": [{"requires_python": ">=3.8", "yanked": false}],
                "24.3": [{"requires_python": ">=3.8", "yanked": true}],
                "25.3": [{"requires_python": ">=3.9", "yanked": false}]
            }
        }"#;
        assert_eq!(pip_pro_python(json, "3.12.1").as_deref(), Some("25.3"));
        assert_eq!(pip_pro_python(json, "3.8.10").as_deref(), Some("24.1"));
        assert_eq!(pip_pro_python(json, "2.7.18").as_deref(), Some("20.3.4"));
        assert_eq!(pip_pro_python(json, "2.6.9"), None);
    }

    #[test]
    fn npm_podle_node_instalace() {
        // Stav z tohohle stroje: npm 6.14.12 pod nvm Node 14.16.1.
        let mut node14 = inst(
            "n14",
            r"C:\Users\IVA\AppData\Roaming\nvm\v14.16.1\node.exe",
            Some("nvm"),
            Some("14.16.1"),
        );
        node14.active = false;
        let mut npm6 = inst(
            "m6",
            r"C:\Users\IVA\AppData\Roaming\nvm\v14.16.1\npm.cmd",
            Some("nvm"),
            Some("6.14.12"),
        );
        npm6.active = false;
        let tools = vec![
            nastroj(
                "node",
                vec![
                    inst(
                        "n21",
                        r"C:\Program Files\nodejs\node.exe",
                        Some("standalone"),
                        Some("21.0.0"),
                    ),
                    node14,
                ],
            ),
            nastroj("npm", vec![npm6]),
            nastroj(
                "pnpm",
                vec![inst(
                    "p",
                    r"C:\Users\IVA\AppData\Roaming\npm\pnpm.cmd",
                    Some("npm"),
                    Some("8.15.0"),
                )],
            ),
        ];
        let v = Vysledky {
            winget: None,
            scoop: None,
            choco: None,
            rustup: None,
            npm: [
                (
                    "npm",
                    Ok(NpmVydani {
                        verze: "12.2.3".into(),
                        engines: Some("^22.22.2 || ^24.15.0 || >=26.0.0".into()),
                    }),
                ),
                (
                    "pnpm",
                    Ok(NpmVydani {
                        verze: "12.29.0".into(),
                        engines: Some(">=22".into()),
                    }),
                ),
            ]
            .into_iter()
            .collect(),
            npm_engines: engines_npm(),
            pip: HashMap::new(),
            git: None,
            node: Some(Ok(parse_node_index(
                r#"[{"version":"v21.7.3","npm":"10.5.0","lts":false},{"version":"v14.21.3","npm":"6.14.18","lts":"Fermium"},{"version":"v14.16.1","npm":"6.14.12","lts":"Fermium"}]"#,
            ))),
            github: HashMap::new(),
        };
        let m = vyhodnot(&tools, &v, None);
        let npm = &m[&("npm".to_string(), "m6".to_string())].info;
        assert_eq!(npm.latest.as_deref(), Some("6.14.18"), "{npm:?}");
        assert!(npm.outdated);
        // pnpm 12 nepoběží na aktivním Node 21: žádné „zastaralé“, žádný příkaz.
        let pnpm = &m[&("pnpm".to_string(), "p".to_string())].info;
        assert!(!pnpm.outdated);
        assert_eq!(pnpm.latest, None);
        assert!(pnpm
            .note
            .as_deref()
            .unwrap()
            .contains("nejdřív aktualizuj Node.js"));

        let dto = sloz(
            &DevToolsDto {
                tools,
                scanned_ts: 0,
            },
            Some(&m),
        );
        let u = |id: &str| {
            dto.tools.iter().find(|t| t.id == id).unwrap().installs[0]
                .update
                .clone()
                .unwrap()
        };
        assert_eq!(
            u("npm").command.as_deref(),
            Some(r"C:\Users\IVA\AppData\Roaming\nvm\v14.16.1\npm.cmd install -g npm@6.14.18")
        );
        assert_eq!(u("pnpm").command, None);
    }

    #[test]
    fn relacni_promenne_z_procesu() {
        // HKLM\…\Session Manager\Environment na tomhle stroji: USERNAME=SYSTEM.
        let sys = vec![
            ("USERNAME".to_string(), "SYSTEM".to_string()),
            (
                "Path".to_string(),
                r"C:\Windows\system32;C:\Users\%USERNAME%\bin".to_string(),
            ),
            ("JAVA_HOME".to_string(), r"C:\Java".to_string()),
        ];
        let e = Prostredi::z_hodnot(sys, Vec::new());
        assert!(!e
            .promenne
            .iter()
            .any(|p| p.nazev.eq_ignore_ascii_case("USERNAME")));
        assert!(e.promenne.iter().any(|p| p.nazev == "JAVA_HOME"));
        let ja = std::env::var("USERNAME").unwrap();
        assert!(
            e.path_text.contains(&format!(r"C:\Users\{ja}\bin")),
            "{}",
            e.path_text
        );
    }

    #[test]
    fn konzole_vystup_vstup_a_zastaveni() {
        // Neškodné příkazy (cmd /c, ping na localhost) — žádná aktualizace.
        let _zamek = ZAMEK_KONZOLE.lock().unwrap_or_else(|e| e.into_inner());
        let cmd =
            std::env::var("ComSpec").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".into());
        let (tx, rx) = mpsc::channel::<Udalost>();
        let tx = Mutex::new(tx);
        let posli: Odesilatel = Arc::new(move |u| {
            let _ = tx.lock().unwrap().send(u);
        });
        let popis = historie::Popis::default;

        // stdout + stderr + kód.
        let argv = vec![
            cmd.clone(),
            "/d".into(),
            "/c".into(),
            "echo ahoj& echo chyba 1>&2& exit 3".into(),
        ];
        let id = spust_konzoli(&argv, posli.clone(), HashSet::new()).unwrap();
        let (radky, konec) = cekej_konec(&rx);
        assert_eq!(konec.run_id, id);
        assert_eq!(konec.code, Some(3));
        assert!(
            radky.iter().any(|r| r.stream == "out" && r.line == "ahoj"),
            "{radky:?}"
        );
        assert!(
            radky
                .iter()
                .any(|r| r.stream == "err" && r.line.trim() == "chyba"),
            "{radky:?}"
        );

        // Otázka bez konce řádku + odpověď přes stdin.
        let argv = vec![
            cmd.clone(),
            "/d".into(),
            "/v:on".into(),
            "/c".into(),
            "set /p A=Pokracovat? [Y/n]: & echo dostal !A!".into(),
        ];
        let id = spust_konzoli(&argv, posli.clone(), HashSet::new()).unwrap();
        match rx.recv_timeout(Duration::from_secs(10)).unwrap() {
            Udalost::Radek(r) => assert!(r.line.contains("[Y/n]"), "{r:?}"),
            u => panic!("{u:?}"),
        }
        posli_stdin(id, "ano").unwrap();
        let (radky, konec) = cekej_konec(&rx);
        assert_eq!(konec.code, Some(0));
        assert!(radky.iter().any(|r| r.line == "dostal ano"), "{radky:?}");

        // Zastavení celého stromu (cmd → ping).
        let argv = vec![
            cmd.clone(),
            "/d".into(),
            "/c".into(),
            "ping -n 60 127.0.0.1 >nul".into(),
        ];
        let id = spust_konzoli(&argv, posli.clone(), HashSet::new()).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let t = Instant::now();
        zastav(id).unwrap();
        let (_, konec) = cekej_konec(&rx);
        assert_eq!(konec.run_id, id);
        assert!(t.elapsed() < Duration::from_secs(5));
        assert!(posli_stdin(id, "x").is_err());

        // Příkaz, který stdin nečte: plná roura zasekne zápis, ale
        // Zastavit i konec běhu musí projít.
        let argv = vec![
            cmd.clone(),
            "/d".into(),
            "/c".into(),
            "ping -n 60 127.0.0.1 >nul".into(),
        ];
        let id = spust_konzoli(&argv, posli.clone(), HashSet::new()).unwrap();
        let pisar = std::thread::spawn(move || {
            let dlouhy = "x".repeat(1000);
            for _ in 0..200 {
                if posli_stdin(id, &dlouhy).is_err() {
                    break;
                }
            }
        });
        std::thread::sleep(Duration::from_millis(800));
        let t = Instant::now();
        zastav(id).unwrap();
        assert!(
            t.elapsed() < Duration::from_secs(1),
            "Zastavit čekalo na zápis"
        );
        let (_, konec) = cekej_konec(&rx);
        assert_eq!(konec.run_id, id);
        pisar.join().unwrap();

        // Spouštěč skončí hned, jeho potomek (ping ~3 s) ještě ne: běh
        // trvá, dokud žije celý strom (jinak by ho job po uvolnění zabil).
        let argv = vec![
            cmd.clone(),
            "/d".into(),
            "/c".into(),
            "start /b ping -n 4 127.0.0.1 >nul 2>nul".into(),
        ];
        let t = Instant::now();
        let id = spust_konzoli(&argv, posli.clone(), HashSet::new()).unwrap();
        let (_, konec) = cekej_konec(&rx);
        assert_eq!(konec.run_id, id);
        assert!(
            t.elapsed() >= Duration::from_secs(2),
            "konec ohlášen dřív, než doběhl potomek ({:?})",
            t.elapsed()
        );

        // Ručně napsaný řádek jde přes cmd.exe doslova (jako v terminálu,
        // včetně & a uvozovek) a v zadané složce.
        let slozka = std::env::temp_dir();
        let id = spust_text(r#"echo "a b"& cd& exit 5"#, &slozka, popis(), posli.clone()).unwrap();
        let (radky, konec) = cekej_konec(&rx);
        assert_eq!((konec.run_id, konec.code), (id, Some(5)));
        assert!(radky.iter().any(|r| r.line == "\"a b\""), "{radky:?}");
        let tmp = norm(&slozka);
        assert!(
            radky.iter().any(|r| norm(Path::new(&r.line)) == tmp),
            "{radky:?}"
        );
        // Víc řádků, NUL, prázdno, přes délku: odmítnout, nic nespustit.
        for zly in [
            "echo a\r\necho b",
            "echo a\nb",
            "a\0b",
            "   ",
            &"x".repeat(MAX_DELKA_PRIKAZU + 1),
        ] {
            assert!(
                spust_text(zly, &slozka, popis(), posli.clone()).is_err(),
                "{zly:?}"
            );
        }

        // Strop souběžných běhů.
        let argv = vec![
            cmd,
            "/d".into(),
            "/c".into(),
            "ping -n 60 127.0.0.1 >nul".into(),
        ];
        let ids: Vec<u32> = (0..MAX_BEHU)
            .map(|_| spust_konzoli(&argv, posli.clone(), HashSet::new()).unwrap())
            .collect();
        assert!(
            spust_konzoli(&argv, posli.clone(), HashSet::new()).is_err(),
            "nad strop už nic"
        );
        for id in &ids {
            zastav(*id).unwrap();
        }
        let mut skoncene = HashSet::new();
        while skoncene.len() < ids.len() {
            if let Udalost::Konec(k) = rx.recv_timeout(Duration::from_secs(20)).unwrap() {
                skoncene.insert(k.run_id);
            }
        }

        // Související aktualizace souběžně ne, nesouvisející ano.
        let set = |ids: &[&str]| {
            ids.iter()
                .map(|s| s.to_string())
                .collect::<HashSet<String>>()
        };
        let a = spust_konzoli(
            &argv,
            posli.clone(),
            set(&["rust", "cargo", "rustup"]),
        )
        .unwrap();
        assert!(spust_konzoli(&argv, posli.clone(), set(&["cargo"])).is_err());
        let b = spust_konzoli(&argv, posli.clone(), set(&["git"])).unwrap();
        for id in [a, b] {
            zastav(id).unwrap();
        }
        let mut skoncene = HashSet::new();
        while skoncene.len() < 2 {
            if let Udalost::Konec(k) = rx.recv_timeout(Duration::from_secs(20)).unwrap() {
                skoncene.insert(k.run_id);
            }
        }

        // Ručně napsaný řádek nečeká na proces, který nechal běžet
        // (drží i zděděné roury) — konec s cmd, nejvýš 3 s na dočtení.
        let t = Instant::now();
        let id = spust_text(
            r#"start /b "" ping -n 8 127.0.0.1 >nul 2>nul <nul"#,
            &slozka,
            popis(),
            posli.clone(),
        )
        .unwrap();
        let (_, konec) = cekej_konec(&rx);
        assert_eq!(konec.run_id, id);
        assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());

        assert!(spust_text("exit 0", &slozka, popis(), posli).is_ok());
    }

    /// Skutečná detekce a kontrola na tomhle stroji (síť, winget list…),
    /// jen čtení. `cargo test -p ui devtools_naostro -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn devtools_naostro() {
        let t = Instant::now();
        let d = detekce(true);
        println!("detekce: {} ms", t.elapsed().as_millis());
        let t = Instant::now();
        let k = kontrola(true);
        println!("kontrola: {} ms\n", t.elapsed().as_millis());
        for tool in &k.tools {
            println!("[{}] {} ({})", tool.category, tool.name, tool.id);
            for i in &tool.installs {
                let u = i.update.as_ref();
                println!(
                    "  {} {:<18} {:<28} {}\n      -> {}{}",
                    if i.active { "*" } else { " " },
                    i.version.as_deref().unwrap_or("?"),
                    i.source.as_deref().unwrap_or("-"),
                    i.path,
                    match u {
                        Some(u) if u.outdated => format!(
                            "ZASTARALÉ, nejnovější {}",
                            u.latest.as_deref().unwrap_or("?")
                        ),
                        Some(u) if u.latest.is_some() =>
                            format!("aktuální ({})", u.latest.as_deref().unwrap_or("")),
                        Some(_) => "nelze ověřit".to_string(),
                        None => "-".to_string(),
                    },
                    u.and_then(|u| u.note.as_deref())
                        .map(|n| format!(" — {n}"))
                        .unwrap_or_default(),
                );
                if let Some(c) = u.and_then(|u| u.command.as_deref()) {
                    println!("      $ {c}");
                }
                for l in &i.usage {
                    println!("      · {l}");
                }
                if let Some(p) = &i.problem {
                    println!("      ! {p}");
                }
                // Jen plán (čtení), nic se nespouští ani nepřesouvá.
                match &i.uninstall {
                    Some(u) if u.mozne => {
                        match odinstalace::plan(&tool.id, &i.key) {
                            Ok(p) => println!("      KOŠ {}", serde_json::to_string(&p).unwrap()),
                            Err(e) => println!("      KOŠ chyba: {e}"),
                        }
                    }
                    u => println!("      KOŠ {u:?}"),
                }
            }
        }
        assert!(!d.tools.is_empty());
        println!(
            "\nDTO (zkráceně): {}",
            &serde_json::to_string(&k).unwrap()
                [..600.min(serde_json::to_string(&k).unwrap().len())]
        );
    }

    #[test]
    fn aktualizovat_vse_jen_z_povoleneho_seznamu() {
        let mut tools = vzorove_nastroje();
        tools.push(nastroj(
            "cargo",
            vec![inst(
                "cg",
                r"C:\Users\X\.cargo\bin\cargo.exe",
                Some("rustup"),
                Some("1.100.1"),
            )],
        ));
        let nic = Doplnky::default();
        let p = |tid: &str, key: &str, d: &Doplnky| {
            let t = tools.iter().find(|t| t.id == tid).unwrap();
            let i = t.installs.iter().find(|i| i.key == key).unwrap();
            sestav_prikaz_vse(&tools, t, i, d)
        };
        let argv = |tid: &str, key: &str, d: &Doplnky| p(tid, key, d).map(|c| c.argv).unwrap();
        let w = r"C:\Users\X\AppData\Local\Microsoft\WindowsApps\winget.exe";
        assert_eq!(
            argv("winget", "w", &nic),
            [w, "upgrade", "--all", "--source", "winget"]
        );
        assert_eq!(argv("scoop", "s", &nic)[1..], ["update", "*"]);
        assert_eq!(argv("choco", "c", &nic)[1..], ["upgrade", "all", "-y"]);
        // Holé `npm update -g` nikdy (viz sestav_balicky_npm).
        assert!(p("npm", "n", &nic).is_err());
        assert_eq!(argv("rustup", "r", &nic)[1..], ["update"]);
        // Zobrazený text = to, co poběží (bez aktivní instalace na PATH plná cesta).
        let c = p("winget", "w", &nic).unwrap();
        assert_eq!(c.display, zobraz_prikaz(&c.argv));
        assert!(c.display.contains("upgrade --all"));
        // pip: jen zjištěné zastaralé balíčky, a jen platná jména.
        assert!(p("pip", "p", &nic).is_err(), "bez zjištění nic");
        let d = Doplnky {
            pip: Some(vec![]),
            ..Default::default()
        };
        assert!(p("pip", "p", &d).unwrap_err().contains("aktuální"));
        let d = Doplnky {
            pip: Some(vec![
                "requests".into(),
                "x & calc".into(),
                "--index-url".into(),
            ]),
            ..Default::default()
        };
        assert_eq!(
            argv("pip", "p", &d),
            [
                r"C:\Python312\python.exe",
                "-m",
                "pip",
                "install",
                "--upgrade",
                "requests"
            ]
        );
        // cargo: s cargo-update jeden příkaz, jinak cargo install se jmény.
        let d = Doplnky {
            cargo_update: true,
            ..Default::default()
        };
        assert_eq!(argv("cargo", "cg", &d)[1..], ["install-update", "-a"]);
        let d = Doplnky {
            cargo: vec!["ripgrep".into(), "bad;x".into()],
            ..Default::default()
        };
        assert_eq!(argv("cargo", "cg", &d)[1..], ["install", "ripgrep"]);
        assert!(p("cargo", "cg", &nic).is_err());
        // .crates2.json: jen crates.io bez vlastních voleb.
        let host = format!("{}-pc-windows-msvc", std::env::consts::ARCH);
        let zaznam = |k: &str, req: &str, feat: &str, ndf: bool, prof: &str| {
            format!(
                r#""{k}": {{"version_req": {req}, "bins": ["x.exe"], "features": [{feat}], "all_features": false, "no_default_features": {ndf}, "profile": "{prof}", "target": "{host}", "rustc": "rustc 1.83.0"}}"#
            )
        };
        let crates2 = format!(
            r#"{{"installs": {{{}, {}, {}, {}, {}, {}}}}}"#,
            zaznam(
                "ripgrep 14.1.0 (registry+https://github.com/rust-lang/crates.io-index)",
                "null",
                "",
                false,
                "release"
            ),
            zaznam(
                "bat 0.24.0 (sparse+https://index.crates.io/)",
                "null",
                "",
                false,
                "release"
            ),
            zaznam(
                "sqlx-cli 0.8.0 (registry+https://github.com/rust-lang/crates.io-index)",
                "null",
                r#""postgres""#,
                true,
                "release"
            ),
            zaznam(
                "foo 1.2.0 (registry+https://github.com/rust-lang/crates.io-index)",
                r#""=1.2""#,
                "",
                false,
                "release"
            ),
            zaznam(
                "dbg 1.0.0 (registry+https://github.com/rust-lang/crates.io-index)",
                "null",
                "",
                false,
                "dev"
            ),
            zaznam(
                "tauri-cli 2.0.0 (git+https://github.com/tauri-apps/tauri#abc)",
                "null",
                "",
                false,
                "release"
            ),
        );
        assert_eq!(cargo_k_aktualizaci(&crates2).unwrap(), ["bat", "ripgrep"]);
        assert_eq!(cargo_k_aktualizaci("nesmysl"), None);
        // Nástroj mimo seznam nemá nic.
        assert!(p("git", "g1", &nic).is_err());
        assert!(p("node", "nd", &nic).is_err());
    }

    #[test]
    fn obnova_po_prikazu_bere_souvisejici_nastroje() {
        let tools = vzorove_nastroje();
        let s = |ids: &[&str]| {
            let mut v: Vec<String> = souvisejici(
                &tools,
                &ids.iter().map(|x| x.to_string()).collect::<Vec<_>>(),
            )
            .into_iter()
            .collect();
            v.sort();
            v
        };
        assert_eq!(s(&["npm"]), ["node", "npm"]);
        assert_eq!(s(&["pip"]), ["pip", "python"]);
        assert_eq!(s(&["rustup"]), ["cargo", "rust", "rustup"]);
        // Scoop/winget: i to, co spravují.
        assert!(s(&["scoop"]).contains(&"git".to_string()));
        assert_eq!(s(&["winget"]).len(), tools.len());
        // Neznámé id nic nepřidá.
        assert!(s(&["neexistuje"]).is_empty());
    }

    fn spust_konzoli(
        argv: &[String],
        posli: Odesilatel,
        nastroje: HashSet<String>,
    ) -> Result<u32, String> {
        let k = Krok::program("test".into(), zobraz_prikaz(argv), argv, None);
        spust_plan(plan_testu(vec![k], nastroje), posli)
    }

    fn plan_testu(kroky: Vec<Krok>, nastroje: HashSet<String>) -> Plan {
        Plan {
            kroky,
            ohlasit: false,
            popis: historie::Popis::default(),
            nastroje,
            preskoceno: Vec::new(),
        }
    }

    fn cekej_konec(rx: &mpsc::Receiver<Udalost>) -> (Vec<OutputEvent>, ExitEvent) {
        let mut radky = Vec::new();
        loop {
            match rx
                .recv_timeout(Duration::from_secs(20))
                .expect("konzole neodpověděla")
            {
                Udalost::Radek(r) => radky.push(r),
                Udalost::Konec(k) => return (radky, k),
            }
        }
    }

    /// Balíčky npm po jednom, s verzí, kterou Node.js unese; ostatní
    /// s důvodem.
    #[test]
    fn balicky_npm_po_jednom() {
        let tools = vzorove_nastroje();
        let t = tools.iter().find(|t| t.id == "npm").unwrap();
        let polozka = |b: &str, cil: Result<&str, &str>| npm::Polozka {
            balik: b.into(),
            ted: Some("1.0.0".into()),
            cil: cil.map(str::to_string).map_err(str::to_string),
        };
        let plan = [
            polozka("typescript", Ok("5.6.2")),
            polozka("@scope/cli", Ok("2.0.1")),
            polozka("eslint", Err("vyžaduje Node.js >=24")),
            polozka("zlo & calc", Ok("1.0.0")),
            polozka("jine", Ok("1 && calc")),
        ];
        let (k, p) = sestav_balicky_npm(&tools, t, &t.installs[0], &plan).unwrap();
        let argv: Vec<&[String]> = k.iter().map(|(_, c)| &c.argv[1..]).collect();
        assert_eq!(
            argv,
            [
                ["install", "-g", "typescript@5.6.2"],
                ["install", "-g", "@scope/cli@2.0.1"]
            ]
        );
        assert_eq!(p, ["eslint: vyžaduje Node.js >=24"]);
        let e = sestav_balicky_npm(&tools, t, &t.installs[0], &plan[2..3]).unwrap_err();
        assert!(e.contains("eslint"), "{e}");
    }

    #[test]
    fn aktualizace_vsech_instalaci() {
        let w = r"C:\W\winget.exe";
        let upd = |mut i: DevInstall, latest: &str, outdated: bool| {
            i.update = Some(UpdateInfo {
                latest: Some(latest.into()),
                outdated,
                command: None,
                note: None,
            });
            i
        };
        let mut rozbita = upd(
            inst("r", r"C:\nvm\v14\node.exe", Some("nvm"), None),
            "14.21.3",
            true,
        );
        rozbita.problem = Some("chybí node.exe".into());
        let node = nastroj(
            "node",
            vec![
                // Skončená lichá řada → LTS, ne Current.
                upd(
                    inst("a", r"C:\A\node.exe", Some("installer"), Some("21.0.0")),
                    "24.1.0",
                    true,
                ),
                upd(
                    inst("b", r"C:\B\node.exe", Some("installer"), Some("24.1.0")),
                    "24.1.0",
                    false,
                ),
                rozbita,
                inst("c", r"C:\C\node.exe", Some("installer"), Some("18.0.0")),
                // Týž příkaz jako první: podruhé ne.
                upd(
                    inst("d", r"C:\D\node.exe", Some("installer"), Some("22.0.0")),
                    "22.9.0",
                    true,
                ),
            ],
        );
        let tools = vec![
            nastroj("winget", vec![inst("w", w, None, None)]),
            node.clone(),
        ];
        let (k, p) = sestav_vsechny(&tools, &node).unwrap();
        assert_eq!(k.len(), 1, "{:?}", k.iter().map(|x| &x.0).collect::<Vec<_>>());
        assert!(k[0].2.argv.contains(&"OpenJS.NodeJS.LTS".to_string()));
        assert!(k[0].2.instalator);
        assert_eq!(p.len(), 4, "{p:?}");
        for (text, kdo) in [
            ("je aktuální", r"C:\B"),
            ("chybí node.exe", r"C:\nvm"),
            ("není ověřená", r"C:\C"),
            ("stejný příkaz", r"C:\D"),
        ] {
            assert!(
                p.iter().any(|x| x.contains(text) && x.contains(kdo)),
                "{text}: {p:?}"
            );
        }
    }

    #[test]
    fn opravy_prikazu_podle_diagnozy() {
        let w = r"C:\W\winget.exe";
        let mut tools = vec![nastroj("winget", vec![inst("w", w, None, None)])];
        // Build Tools: jen Visual Studio Installer.
        let vs = nastroj(
            "msvc",
            vec![inst(
                "v",
                r"C:\VS\cl.exe",
                Some("winget:Microsoft.VisualStudio.2022.BuildTools"),
                Some("17.0"),
            )],
        );
        assert_eq!(sestav_prikaz(&tools, &vs, &vs.installs[0]), None);
        // Oracle JRE: upozornění, že se stará Java odebere napřed.
        let java = nastroj(
            "java",
            vec![inst(
                "j",
                r"C:\J\java.exe",
                Some("winget:Oracle.JavaRuntimeEnvironment"),
                Some("1.8.0_503"),
            )],
        );
        let c = sestav_prikaz(&tools, &java, &java.installs[0]).unwrap();
        assert!(c.note.unwrap().contains("odinstaluje starou"));
        assert!(!c.argv.iter().any(|a| a.contains("agreements")));
        // Rozbité npm: přímo node.exe + npm-cli.js, a i bez kontroly verzí.
        let mut n = inst("n", r"C:\P\npm.cmd", Some("npm"), Some("12.2.3"));
        n.problem = Some("nepoběží".into());
        assert_eq!(
            sestav_prikaz(&tools, &nastroj("npm", vec![n.clone()]), &n),
            None,
            "bez čeho opravit žádný příkaz"
        );
        n.oprava_npm = Some(npm::OpravaNpm {
            node: r"C:\N\node.exe".into(),
            cli: r"C:\N\node_modules\npm\bin\npm-cli.js".into(),
            verze: "10.2.0".into(),
        });
        tools.push(nastroj("npm", vec![n.clone()]));
        tools.push(nastroj(
            "pnpm",
            vec![{
                let mut p = inst("p", r"C:\P\pnpm.cmd", Some("npm"), Some("8.0.0"));
                p.update = Some(UpdateInfo {
                    latest: Some("9.0.0".into()),
                    outdated: true,
                    command: None,
                    note: None,
                });
                p
            }],
        ));
        let d = sloz(
            &DevToolsDto {
                tools,
                scanned_ts: 0,
            },
            None,
        );
        let npm = &d.tools[1].installs[0];
        let c = sestav_prikaz(&d.tools, &d.tools[1], npm).unwrap();
        assert_eq!(
            c.argv,
            [
                r"C:\N\node.exe",
                r"C:\N\node_modules\npm\bin\npm-cli.js",
                "install",
                "-g",
                "npm@10.2.0"
            ]
        );
        assert!(npm.update.as_ref().unwrap().outdated);
        assert!(!npm.update_all, "rozbitým npm se balíčky neaktualizují");
        // pnpm přes rozbité npm ne — nejdřív oprava.
        assert_eq!(
            sestav_prikaz(&d.tools, &d.tools[2], &d.tools[2].installs[0]),
            None
        );
    }

    #[test]
    fn skoncena_rada_node_a_pribalene_npm() {
        let mut pribalene = inst(
            "p",
            r"C:\N\npm.cmd",
            Some("installer"),
            Some("10.2.0"),
        );
        pribalene.npm_prefix = Some(r"C:\P".into());
        let tools = vec![
            nastroj(
                "node",
                vec![inst(
                    "n",
                    r"C:\N\node.exe",
                    Some("installer"),
                    Some("21.0.0"),
                )],
            ),
            nastroj(
                "npm",
                vec![
                    pribalene,
                    inst("g", r"C:\P\npm.cmd", Some("npm"), Some("10.9.0")),
                ],
            ),
        ];
        let v = Vysledky {
            winget: None,
            scoop: None,
            choco: None,
            rustup: None,
            npm: HashMap::new(),
            npm_engines: engines_npm(),
            pip: HashMap::new(),
            git: None,
            node: Some(Ok(parse_node_index(
                r#"[{"version":"v25.1.0","npm":"11.6.0","lts":false},{"version":"v24.9.0","npm":"11.5.0","lts":"Krypton"},{"version":"v21.7.3","npm":"10.5.0","lts":false}]"#,
            ))),
            github: HashMap::new(),
        };
        let m = vyhodnot(&tools, &v, None);
        let node = &m[&("node".to_string(), "n".to_string())].info;
        assert_eq!(node.latest.as_deref(), Some("24.9.0"));
        assert!(node.note.as_deref().unwrap().contains("není podporovaná"));
        // Přibalené npm jen předává práci druhému: zastaralé být nemůže.
        let npm = &m[&("npm".to_string(), "p".to_string())].info;
        assert!(!npm.outdated && npm.latest.is_none(), "{npm:?}");
        assert!(!ma_vse(&tools, &tools[1], &tools[1].installs[0]));
        assert!(ma_vse(&tools, &tools[1], &tools[1].installs[1]));
    }

    /// npm z nejnovějšího vydání řady na starším Node.js téže řady nemusí
    /// běžet: Node 20.0.0 (npm 9.6.4) × npm 10.8.2, které chce aspoň 20.5.
    #[test]
    fn npm_rady_jen_kdyz_na_node_pobezi() {
        let tools = |node: &str| {
            vec![
                nastroj("node", vec![inst("n", r"C:\N\node.exe", Some("installer"), Some(node))]),
                nastroj("npm", vec![inst("m", r"C:\N\npm.cmd", Some("installer"), Some("9.6.4"))]),
            ]
        };
        let mut v = Vysledky {
            winget: None,
            scoop: None,
            choco: None,
            rustup: None,
            npm: [(
                "npm",
                Ok(NpmVydani {
                    verze: "12.2.3".into(),
                    engines: Some("^22.22.2 || ^24.15.0 || >=26.0.0".into()),
                }),
            )]
            .into_iter()
            .collect(),
            npm_engines: engines_npm(),
            pip: HashMap::new(),
            git: None,
            node: Some(Ok(parse_node_index(
                r#"[{"version":"v20.19.0","npm":"10.8.2","lts":"Iron"},{"version":"v20.0.0","npm":"9.6.4","lts":false}]"#,
            ))),
            github: HashMap::new(),
        };
        let klic = ("npm".to_string(), "m".to_string());
        let i = &vyhodnot(&tools("20.0.0"), &v, None)[&klic].info;
        assert!(!i.outdated, "{i:?}");
        assert_eq!(i.latest.as_deref(), Some("9.6.4"));
        assert!(i.note.as_deref().unwrap().contains("nejdřív aktualizuj Node.js"));
        let i = &vyhodnot(&tools("20.6.0"), &v, None)[&klic].info;
        assert_eq!((i.latest.as_deref(), i.outdated), (Some("10.8.2"), true));
        // Oprava rozbitého: na 20.0.0 jen přibalená verze.
        let mut roz = tools("20.0.0");
        roz[1].installs[0].problem = Some("rozbité".into());
        roz[1].installs[0].oprava_npm = Some(npm::OpravaNpm {
            node: r"C:\N\node.exe".into(),
            cli: r"C:\N\node_modules\npm\bin\npm-cli.js".into(),
            verze: "9.6.4".into(),
        });
        let i = &vyhodnot(&roz, &v, None)[&klic].info;
        assert_eq!(i.latest.as_deref(), Some("9.6.4"));
        // Požadavky nezjištěné: nic se neslibuje.
        v.npm_engines.clear();
        assert_eq!(npm_k_overeni(&tools("20.0.0"), &v), ["10.8.2"]);
        let i = &vyhodnot(&tools("20.6.0"), &v, None)[&klic].info;
        assert!(!i.outdated && i.latest.is_none());
    }

    /// Plán běhu: kódy instalátorů u choco, ověření za každou instalací
    /// npm a upozornění na běžící programy u hromadné aktualizace.
    #[test]
    fn plan_behu_rodina_overeni_a_upozorneni() {
        let prikaz = |argv: &[&str], instalator| DevCommand {
            argv: argv.iter().map(|s| s.to_string()).collect(),
            display: argv.join(" "),
            cwd: None,
            note: None,
            skipped: vec![],
            instalator,
        };
        let beh = |kroky: Vec<(&str, DevCommand)>| Sestaveno {
            ukaz: kroky[0].1.clone(),
            kroky: kroky
                .into_iter()
                .map(|(k, c)| (k.to_string(), k.to_string(), c))
                .collect(),
            nazev: "x".into(),
            misto: None,
        };
        let mut git = inst("g", r"D:\Git\cmd\git.exe", Some("winget:Git.Git"), Some("2.34.1"));
        git.root = r"D:\Git".into();
        let zastarale = UpdateInfo {
            latest: Some("2.56.0".into()),
            outdated: true,
            command: None,
            note: None,
        };
        let tools = vec![
            nastroj("winget", vec![inst("w", r"C:\W\winget.exe", None, Some("1.30"))]),
            nastroj("git", vec![git.clone()]),
            nastroj(
                "npm",
                vec![
                    inst("a", r"C:\A\npm.cmd", Some("npm"), Some("10.2.0")),
                    inst("b", r"C:\B\npm.cmd", Some("nvm"), Some("6.14.12")),
                ],
            ),
        ];
        let choco = prikaz(&["choco", "upgrade", "git", "-y"], true);
        let p = plan_behu(&tools, "git", Rozsah::Instalace, beh(vec![("g", choco)]));
        assert_eq!(p.kroky[0].rodina, vysledek::Rodina::Instalator);
        assert!(vysledek::vyznam(Some(3010), p.kroky[0].rodina, None).ok);
        let w = || prikaz(&["winget", "upgrade", "--all"], true);
        let p = plan_behu(&tools, "git", Rozsah::Instalace, beh(vec![("g", w())]));
        assert_eq!(p.kroky[0].rodina, vysledek::Rodina::Winget);

        // Dvě instalace npm: každá se ověří hned po svém příkazu.
        let n = |d: &str| prikaz(&[d, "install", "-g", "npm@1.2.3"], false);
        let b = beh(vec![("a", n(r"C:\A\npm.cmd")), ("b", n(r"C:\B\npm.cmd"))]);
        let p = plan_behu(&tools, "npm", Rozsah::Vsechny, b);
        let nazvy: Vec<&str> = p.kroky.iter().map(|k| k.nazev.as_str()).collect();
        assert_eq!(nazvy, ["a", "ověření", "b", "ověření"]);
        // Balíčky: ověření jen jedno, na konci.
        let b = beh(vec![("a", n(r"C:\A\npm.cmd")), ("a", n(r"C:\A\npm.cmd"))]);
        let p = plan_behu(&tools, "npm", Rozsah::Balicky, b);
        assert_eq!(p.kroky.len(), 3);

        // winget upgrade --all: hlídají se jen zastaralé nástroje z wingetu.
        let env = Prostredi::z_hodnot(Vec::new(), Vec::new());
        assert!(hlidat_spravce(&tools, "winget", &env).is_empty());
        let mut tools = tools;
        tools[1].installs[0].update = Some(zastarale);
        let h = hlidat_spravce(&tools, "winget", &env);
        assert_eq!(h.len(), 1);
        assert!(!h[0].blokuje && h[0].koreny == [r"d:\git"]);
        assert!(hlidat_spravce(&tools, "choco", &env).is_empty());
        let p = plan_behu(&tools, "winget", Rozsah::Balicky, beh(vec![("w", w())]));
        assert_eq!(p.kroky[0].nazev, "kontrola běžících programů");
    }

    /// Víc kroků: selhání další nezastaví, navazující krok po selhání
    /// neběží, a naráz smí běžet jen jeden instalátor.
    #[test]
    fn plan_vice_kroku_a_jeden_instalator() {
        let _zamek = ZAMEK_KONZOLE.lock().unwrap_or_else(|e| e.into_inner());
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let posli: Odesilatel = Arc::new(move |u| {
            let _ = tx.lock().unwrap().send(u);
        });
        let cmd = proc_env("SystemRoot")
            .join(r"System32\cmd.exe")
            .to_string_lossy()
            .to_string();
        let krok = |nazev: &str, co: &str| {
            let argv = [cmd.clone(), "/d".into(), "/c".into(), co.to_string()];
            Krok::program(nazev.into(), co.into(), &argv, None)
        };
        let mut plan = plan_testu(
            vec![
                krok("první", "exit 3"),
                krok("druhý", "echo dva"),
                Krok::vnitrni("úklid", true, |hlas, _| {
                    hlas.sys("uklizeno");
                    Ok(())
                }),
            ],
            HashSet::new(),
        );
        plan.ohlasit = true;
        plan.preskoceno = vec!["třetí: je aktuální".into()];
        spust_plan(plan, posli.clone()).unwrap();
        let (radky, konec) = cekej_konec(&rx);
        let ma = |t: &str| radky.iter().any(|r| r.line.contains(t));
        assert!(!konec.ok);
        assert_eq!(konec.code, Some(3));
        assert!(konec.vyznam.as_deref().unwrap().contains("první"));
        assert!(ma("Přeskočeno: třetí") && ma("dva") && !ma("uklizeno"), "{radky:?}");

        // Druhý instalátor se nespustí, dokud první běží. Krok čeká uvnitř,
        // takže se žádný skutečný instalátor ani MSI netýká.
        let mut a = plan_testu(
            vec![Krok::vnitrni("a", false, |_, zastavit| {
                while !zastavit.load(AtomOrd::Relaxed) {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Ok(())
            })],
            HashSet::from(["git".to_string()]),
        );
        a.kroky[0].instalator = true;
        let id = spust_plan(a, posli.clone()).unwrap();
        let mut b = plan_testu(
            vec![krok("b", "exit 0")],
            HashSet::from(["node".to_string()]),
        );
        b.kroky[0].instalator = true;
        let e = spust_plan(b, posli.clone()).unwrap_err();
        assert!(e.contains("jen jednu instalaci"), "{e}");
        zastav(id).unwrap();
        let (_, konec) = cekej_konec(&rx);
        assert!(!konec.ok);
        assert_eq!(konec.vyznam.as_deref(), Some("zastaveno uživatelem"));
    }

    #[test]
    fn cekani_na_windows_installer() {
        use std::sync::atomic::AtomicBool;
        let posli: Odesilatel = Arc::new(|_| {});
        let mut hlas = beh::Hlas::testovaci(posli);
        let ms = Duration::from_millis;
        let ne = AtomicBool::new(false);
        let mut cekej = |pracuje: &dyn Fn() -> bool, limit| {
            beh::pockej_na_msi(pracuje, limit, ms(1), &ne, &mut hlas)
        };
        assert!(cekej(&|| false, ms(0)).is_ok());
        // Doběhne po třetím dotazu.
        let n = AtomicU32::new(0);
        assert!(cekej(&|| n.fetch_add(1, AtomOrd::Relaxed) < 3, ms(5000)).is_ok());
        assert!(n.load(AtomOrd::Relaxed) >= 4);
        assert!(cekej(&|| true, ms(20)).unwrap_err().contains("Windows Installer"));
    }
}
