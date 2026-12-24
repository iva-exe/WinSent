//! Dev tools → Projekty: místní projekty, které vývojářské nástroje
//! používají, a pohled do jejich gitu.
//!
//! Hledání bez procházení disku: služba má MFT index svazků (Files,
//! Vyhledávání) a ten se tu jen ptá na jména značek — `Cargo.toml`,
//! `package-lock.json`, `.git`… Z nálezu se kořen projektu odvodí
//! nahoru po rodičích (nejbližší složka s `.git`, jinak složka značky)
//! a typ projektu se dočte z výpisu jeho kořenové složky. Index vrací
//! na dotaz nejvýš 300 nálezů (strop služby), proto se hledá i podle
//! vzácnějších značek (zámky balíčků), které ve vendor složkách nebývají.
//!
//! Git jen ke čtení: pevné argv (`status`, `log`, `remote`), žádný
//! fetch/pull/push ani zápis. `GIT_OPTIONAL_LOCKS=0` — status jinak
//! umí potichu přepsat index (obnovení stat údajů) a vzít si na to
//! zámek, který by vedle běžícího IDE způsobil „index.lock exists“.
//! `core.fsmonitor=false` — fsmonitor by po `git status` nechal běžet
//! démona. Nastavení repozitáře umí spouštět programy (filtry, lazy
//! fetch) a složka mohla přijít ze staženého archivu: viz `GIT_ENV`
//! a `git_stav`. Z UI přichází jen id projektu (klíč do vlastní cache)
//! a id složky stromu, které vydal tenhle modul; cesty jsou vždy naše.

use super::*;

// Moduly projektu (deklarované závislosti), zdraví a „Ve projektech“.
pub mod ide;
pub mod moduly;
pub mod prehled;
pub mod procesy;

// ─────────────────────────────── DTO ───────────────────────────────

/// Odpověď `query_dev_projects`.
#[derive(Debug, Clone, Serialize)]
pub struct ProjektyDto {
    pub projects: Vec<Projekt>,
    pub scanned_ts: i64,
    /// Svazky, na kterých index hledal ("C:", "D:").
    pub volumes: Vec<String>,
    /// Proč seznam nemusí být úplný (služba neběží, svazek bez indexu…).
    pub notes: Vec<String>,
    /// Je git, kterým jde číst stav repozitářů?
    pub git_found: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Projekt {
    /// Stabilní: hash normalizované cesty kořene.
    pub id: String,
    pub name: String,
    pub path: String,
    /// rust | node | npm | pnpm | yarn | bun | deno | maven | gradle |
    /// python | dotnet | go | cmake | vs | docker
    pub stacks: Vec<String>,
    /// Id nástrojů z detekce, které projekt používá (rust, node, git…).
    pub tools: Vec<String>,
    /// None = kořen není git repozitář.
    pub git: Option<GitSouhrn>,
    #[serde(skip)]
    root: PathBuf,
}

/// Stav repozitáře z `git status --porcelain=v2 --branch`.
#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct GitSouhrn {
    pub branch: Option<String>,
    pub detached: bool,
    pub oid: Option<String>,
    pub upstream: Option<String>,
    pub ahead: Option<u32>,
    pub behind: Option<u32>,
    pub staged: u32,
    pub modified: u32,
    pub untracked: u32,
    pub conflicts: u32,
    pub dirty: bool,
    /// Git stav nevrátil (cizí vlastník → safe.directory, limit…).
    pub error: Option<String>,
}

/// Odpověď `query_dev_project`.
#[derive(Debug, Clone, Serialize)]
pub struct ProjektDetail {
    pub id: String,
    pub path: String,
    pub git: Option<GitDetail>,
    pub loaded_ts: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct GitDetail {
    pub status: GitSouhrn,
    pub remotes: Vec<GitRemote>,
    pub last_commit: Option<GitCommit>,
    /// Řádky grafu shora (nejnovější první), případně s uzlem
    /// „neuložené změny“ nahoře.
    pub graph: Vec<GrafRadek>,
    /// Kolik pruhů graf potřebuje (šířka SVG).
    pub lanes: u32,
    pub log_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct GitRemote {
    pub name: String,
    /// Adresa pro fetch, bez přihlašovacích údajů.
    pub url: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct GitCommit {
    pub hash: String,
    pub short: String,
    pub author: String,
    pub ts: i64,
    pub subject: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct GitRef {
    pub name: String,
    /// head | local | remote | tag
    pub kind: &'static str,
}

/// Úsečka mezi tímto řádkem a dalším: z pruhu `from` do pruhu `to`.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct GrafCara {
    pub from: u32,
    pub to: u32,
    /// Barva = pruh, kterému čára patří (UI ji bere z palety modulo).
    pub color: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct GrafRadek {
    /// Prázdný u uzlu „neuložené změny“.
    pub hash: String,
    pub short: String,
    pub parents: Vec<String>,
    pub author: String,
    pub ts: i64,
    pub subject: String,
    pub lane: u32,
    /// commit | merge | tag | worktree
    pub kind: &'static str,
    pub refs: Vec<GitRef>,
    pub lines: Vec<GrafCara>,
}

/// Odpověď `query_dev_project_tree`.
#[derive(Debug, Clone, Serialize)]
pub struct StromDto {
    pub nodes: Vec<UzelStromu>,
    /// Těžké/sestavovací složky, které se schválně neukazují.
    pub hidden: Vec<String>,
    /// Složka má víc položek, než se posílá.
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct UzelStromu {
    /// Id složky (rozbalení) nebo souboru (otevření v IDE); odkazy id
    /// nemají. Vydává ho host, UI ho jen vrací — žádná cesta z UI.
    pub id: Option<String>,
    pub name: String,
    pub dir: bool,
    /// Symlink/junction: neukazuje se dovnitř (mohl by vést ven z projektu).
    pub link: bool,
    /// M | A | D | R | U | ?
    pub status: Option<String>,
    /// U složky: nejzávažnější stav uvnitř.
    pub rollup: Option<String>,
    pub size: Option<u64>,
}

// ───────────────────────────── značky ─────────────────────────────

/// Co se hledá v indexu. `true` = přípona (`.csproj`), jinak celé jméno.
const ZNACKY: &[(&str, bool)] = &[
    (".git", false),
    ("Cargo.toml", false),
    ("Cargo.lock", false),
    ("package.json", false),
    ("package-lock.json", false),
    ("pnpm-lock.yaml", false),
    ("yarn.lock", false),
    ("bun.lockb", false),
    ("bun.lock", false),
    ("deno.json", false),
    ("pom.xml", false),
    ("build.gradle", false),
    ("build.gradle.kts", false),
    ("pyproject.toml", false),
    ("requirements.txt", false),
    ("go.mod", false),
    ("CMakeLists.txt", false),
    ("Dockerfile", false),
    (".csproj", true),
    (".sln", true),
];

/// Strop služby na jeden dotaz (`SearchFiles` → `limit.min(300)`).
const NALEZU_NA_DOTAZ: u32 = 300;
/// Víc projektů seznam neunese přehledně a git stav by trval dlouho.
const MAX_PROJEKTU: usize = 400;

/// Typ projektu podle jména souboru v jeho složce (malými písmeny).
fn stack_znacky(n: &str) -> Option<&'static str> {
    Some(match n {
        "cargo.toml" | "cargo.lock" => "rust",
        "package.json" => "node",
        "package-lock.json" | "npm-shrinkwrap.json" => "npm",
        "pnpm-lock.yaml" | "pnpm-workspace.yaml" => "pnpm",
        "yarn.lock" | ".yarnrc.yml" => "yarn",
        "bun.lockb" | "bun.lock" | "bunfig.toml" => "bun",
        "deno.json" | "deno.jsonc" => "deno",
        "pom.xml" | "mvnw" => "maven",
        "build.gradle"
        | "build.gradle.kts"
        | "settings.gradle"
        | "settings.gradle.kts"
        | "gradlew" => "gradle",
        "pyproject.toml" | "requirements.txt" | "setup.py" | "pipfile" | "setup.cfg" => "python",
        "go.mod" => "go",
        "cmakelists.txt" => "cmake",
        "dockerfile"
        | "docker-compose.yml"
        | "docker-compose.yaml"
        | "compose.yml"
        | "compose.yaml" => "docker",
        _ if n.ends_with(".csproj") || n.ends_with(".fsproj") || n.ends_with(".vbproj") => "dotnet",
        _ if n.ends_with(".sln") || n.ends_with(".slnx") || n.ends_with(".vcxproj") => "vs",
        _ => return None,
    })
}

/// Pořadí typů v UI a nástroje z detekce, které k nim patří.
const STACKY: &[(&str, &[&str])] = &[
    ("rust", &["rust", "cargo", "rustup"]),
    ("node", &["node"]),
    ("npm", &["npm", "node"]),
    ("pnpm", &["pnpm", "node"]),
    ("yarn", &["yarn", "node"]),
    ("bun", &["bun"]),
    ("deno", &["deno"]),
    ("maven", &["java"]),
    ("gradle", &["java"]),
    ("python", &["python", "pip"]),
    ("dotnet", &["dotnet"]),
    ("go", &["go"]),
    ("cmake", &["cmake"]),
    ("vs", &["msvc"]),
    ("docker", &["docker"]),
];

/// Složky, pod kterými projekty nejsou: závislosti, sestavení, cache
/// správců balíčků, systém, koš. Porovnává se po složkách cesty.
const VYLOUCENE: &[&str] = &[
    "node_modules",
    "target",
    "appdata",
    "program files",
    "program files (x86)",
    "programdata",
    "windows",
    "windows.old",
    "$recycle.bin",
    "system volume information",
    "$windows.~bt",
    "$windows.~ws",
    ".cargo",
    ".rustup",
    "site-packages",
    "dist-packages",
    ".m2",
    ".gradle",
    ".nuget",
    ".npm",
    ".pnpm-store",
    ".yarn",
    "bower_components",
    "vendor",
    ".venv",
    "venv",
    "__pycache__",
    ".tox",
    ".git",
    "scoop",
    ".vscode",
    ".vscode-insiders",
    ".vs",
    "msys64",
    "cygwin",
    "cygwin64",
    ".conda",
    "anaconda3",
    "miniconda3",
    "dist",
    ".svelte-kit",
    ".next",
    ".nuxt",
    ".output",
    ".angular",
    ".turbo",
    ".parcel-cache",
    "obj",
    ".cache",
    // Nainstalované hry a balíčky enginů nejsou projekty uživatele, i když
    // nesou package.json nebo .git (workshop Steamu, cache balíčků Unity).
    "steamapps",
    "epic games",
    "packagecache",
    "builtinpackages",
];

/// Leží složka `dir` (normalizovaná) pod vyloučenou složkou?
fn vyloucena(dir: &str) -> bool {
    let casti: Vec<&str> = dir.split('\\').collect();
    casti.iter().any(|c| VYLOUCENE.contains(c))
        // Cache modulů Go: …\go\pkg\mod\…; instalace editoru Unity:
        // …\Editor\Data\… (stovky package.json vestavěných balíčků).
        || casti
            .windows(2)
            .any(|w| matches!((w[0], w[1]), ("pkg", "mod") | ("editor", "data")))
}

/// Složky příliš obecné na to, aby byly projektem: kořen disku, profil
/// a jeho Plocha/Dokumenty/Stažené. `.git` v profilu (dotfiles) by jinak
/// spolkl všechno pod sebou.
fn obecna(dir: &str, profil: &str) -> bool {
    if dir.len() <= 3 || !dir.contains('\\') {
        return true;
    }
    if profil.is_empty() {
        return false;
    }
    if dir == profil {
        return true;
    }
    if let Some(pod) = dir.strip_prefix(profil).and_then(|r| r.strip_prefix('\\')) {
        return matches!(
            pod,
            "desktop" | "documents" | "downloads" | "onedrive" | "source" | "source\\repos"
        );
    }
    // C:\Users, D:\Users
    dir.get(3..)
        .is_some_and(|r| r.eq_ignore_ascii_case("users"))
}

/// Odpovídá nález značce? Index hledá podřetězec, takže na „bun.lock“
/// vrátí i „bun.lockb“ a na „.sln“ i „x.sln.DotSettings“.
fn sedi_znacka(jmeno: &str, znacka: &str, pripona: bool) -> bool {
    if pripona {
        jmeno.len() > znacka.len()
            && jmeno
                .get(jmeno.len() - znacka.len()..)
                .is_some_and(|k| k.eq_ignore_ascii_case(znacka))
    } else {
        jmeno.eq_ignore_ascii_case(znacka)
    }
}

// ───────────────────────────── hledání ─────────────────────────────

/// Nález z indexu po filtru: složka značky a jméno značky.
struct NalezZnacky {
    slozka: PathBuf,
    jmeno: String,
}

/// Dotazy do indexu služby. Vrací nálezy, svazky a poznámky.
fn hledej_znacky() -> (Vec<NalezZnacky>, Vec<String>, Vec<String>) {
    let mut poznamky = Vec::new();
    let svazky: Vec<char> = match crate::roura::volej(ipc::client::query_volumes) {
        Ok((v, _)) => v
            .into_iter()
            .filter(|v| v.fixed && v.fs.eq_ignore_ascii_case("NTFS"))
            .map(|v| v.letter)
            .collect(),
        Err(e) => {
            poznamky.push(format!(
                "Projekty hledá index souborů služby WinSent a ta neodpovídá ({e})."
            ));
            return (Vec::new(), Vec::new(), poznamky);
        }
    };
    let ulohy: Vec<(char, &'static str, bool)> = svazky
        .iter()
        .flat_map(|l| ZNACKY.iter().map(move |(z, p)| (*l, *z, *p)))
        .collect();
    // Pár dotazů naráz: služba je obslouží souběžně, sama roura pak
    // nečeká na každý průchod indexem zvlášť. Víc by jen přetahovalo
    // službu o procesor, který potřebuje na sběr dat.
    let vysledky = paralelne(ulohy, 3, |(l, z, p)| {
        let r =
            crate::roura::volej(|| ipc::client::search_files(l, z.to_string(), NALEZU_NA_DOTAZ));
        (l, z, p, r)
    });
    let mut nalezy = Vec::new();
    let mut chyby_svazku: HashSet<char> = HashSet::new();
    let mut plne: Vec<&str> = Vec::new();
    for (l, z, p, r) in vysledky {
        let hity = match r {
            Ok(h) => h,
            Err(e) => {
                if chyby_svazku.insert(l) {
                    poznamky.push(format!("Svazek {l}: index nejde prohledat ({e})."));
                }
                continue;
            }
        };
        let presnych = hity.iter().filter(|h| sedi_znacka(&h.name, z, p)).count();
        if presnych as u32 >= NALEZU_NA_DOTAZ && !plne.contains(&z) {
            plne.push(z);
        }
        for h in hity {
            if !sedi_znacka(&h.name, z, p) {
                continue;
            }
            let Some(slozka) = Path::new(&h.path).parent() else {
                continue;
            };
            if vyloucena(&norm(slozka)) {
                continue;
            }
            nalezy.push(NalezZnacky {
                slozka: slozka.to_path_buf(),
                jmeno: h.name,
            });
        }
    }
    if !plne.is_empty() {
        poznamky.push(format!(
            "Index vrací nejvýš {NALEZU_NA_DOTAZ} nálezů na dotaz; u {} jich bylo víc, část projektů proto může chybět.",
            plne.join(", ")
        ));
    }
    (
        nalezy,
        svazky.iter().map(|l| format!("{l}:")).collect(),
        poznamky,
    )
}

/// Nejbližší složka s `.git` od `dir` nahoru (bez obecných složek).
/// Paměť přes všechny nálezy: sourozenci sdílí rodiče a každá složka
/// se zjišťuje jen jednou.
fn git_koren(
    dir: &Path,
    profil: &str,
    pamet: &mut HashMap<String, Option<PathBuf>>,
) -> Option<PathBuf> {
    let mut cesta: Vec<String> = Vec::new();
    let mut d = Some(dir);
    let mut vysledek = None;
    while let Some(x) = d {
        let k = norm(x);
        if let Some(v) = pamet.get(&k) {
            vysledek = v.clone();
            break;
        }
        if obecna(&k, profil) {
            break;
        }
        cesta.push(k);
        if x.join(".git").exists() {
            vysledek = Some(x.to_path_buf());
            break;
        }
        d = x.parent();
    }
    for k in cesta {
        pamet.insert(k, vysledek.clone());
    }
    vysledek
}

/// Typy projektu z jeho kořenové složky (jedno čtení složky).
fn stacky_korene(root: &Path) -> HashSet<&'static str> {
    std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| stack_znacky(&e.file_name().to_string_lossy().to_lowercase()))
        .collect()
}

/// Kořen → (je git, typy). Seskupení nálezů a sloučení vnořených.
fn sestav_koreny(
    nalezy: &[NalezZnacky],
    profil: &str,
    pamet: &mut HashMap<String, Option<PathBuf>>,
) -> Vec<(PathBuf, bool, HashSet<&'static str>)> {
    let mut koreny: HashMap<String, (PathBuf, bool, HashSet<&'static str>)> = HashMap::new();
    for n in nalezy {
        let (root, git) = match git_koren(&n.slozka, profil, pamet) {
            Some(r) => (r, true),
            None => {
                if obecna(&norm(&n.slozka), profil) {
                    continue;
                }
                (n.slozka.clone(), false)
            }
        };
        let e = koreny
            .entry(norm(&root))
            .or_insert_with(|| (root, git, HashSet::new()));
        e.1 |= git;
        if let Some(s) = stack_znacky(&n.jmeno.to_lowercase()) {
            e.2.insert(s);
        }
    }
    // Vnořené bez gitu: člen workspace (Cargo, npm, Gradle) patří
    // k vnějšímu projektu stejného typu. Cizí typ zůstává samostatně —
    // zbloudilý requirements.txt v D:\Projekty nesmí spolknout všechno
    // pod sebou. Repozitáře zůstávají vždy (vnořený repozitář je jiný
    // projekt se svou historií).
    let mut klice: Vec<String> = koreny.keys().cloned().collect();
    klice.sort_by_key(|k| k.len());
    for k in &klice {
        let Some((_, git, st)) = koreny.get(k).cloned() else {
            continue;
        };
        if git {
            continue;
        }
        let rodic = klice
            .iter()
            .filter(|o| o.len() < k.len() && pod(k, o))
            .filter(|o| koreny.get(*o).is_some_and(|(_, _, s)| !s.is_disjoint(&st)))
            .max_by_key(|o| o.len())
            .cloned();
        if let Some(r) = rodic {
            koreny.remove(k);
            if let Some(e) = koreny.get_mut(&r) {
                e.2.extend(st);
            }
        }
    }
    koreny.into_values().collect()
}

// ─────────────────────────────── git ───────────────────────────────

/// Proměnné pro každý git: jen čtení, nikdy se na nic neptat a nic
/// nestahovat — neúplný klon by si chybějící objekty stáhl sám, a to
/// příkazem z nastavení repozitáře (core.sshCommand, uploadpack).
const GIT_ENV: &[(&str, &str)] = &[
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GCM_INTERACTIVE", "never"),
    ("GIT_PAGER", ""),
    ("GIT_NO_LAZY_FETCH", "1"),
    // Totéž pro git starší než 2.44: žádný protokol není povolený.
    ("GIT_ALLOW_PROTOCOL", "none"),
    ("LC_ALL", "C"),
];

/// Začátek argv pro git nad projektem. Kořen je vždy náš (z indexu,
/// ověřený), nikdy text z UI.
fn git_args<'a>(root: &'a str, prikaz: &[&'a str]) -> Vec<&'a str> {
    let mut v = vec![
        "-C",
        root,
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.quotepath=false",
        // S neplatnou složkou .git by git vzal za repozitář samotný kořen.
        "-c",
        "safe.bareRepository=explicit",
    ];
    v.extend_from_slice(prikaz);
    v
}

const STATUS: &[&str] = &[
    "status",
    "--porcelain=v2",
    "--branch",
    "-z",
    "--untracked-files=normal",
    "--ignore-submodules=all",
];

/// Formát záznamu logu: hash, rodiče, odkazy, autor, čas, předmět.
const LOG_FORMAT: &str = "--format=%H%x1f%P%x1f%D%x1f%an%x1f%at%x1f%s%x1e";
const LOG_N: &str = "50";

fn git(
    exe: &Path,
    root: &Path,
    prikaz: &[&str],
    limit_s: u64,
    env: &Prostredi,
) -> Result<Vec<u8>, String> {
    let r = root.to_string_lossy();
    let args = git_args(&r, prikaz);
    // Repozitář je kořen, nikdy složka nad ním.
    let strop = root.parent().unwrap_or(root).to_string_lossy();
    let mut navic = GIT_ENV.to_vec();
    navic.push(("GIT_CEILING_DIRECTORIES", &strop));
    match spust_syrove(exe, &args, Duration::from_secs(limit_s), env, &navic) {
        None => Err("git nedoběhl včas".into()),
        Some(v) if v.kod == Some(0) => Ok(v.out),
        Some(v) => {
            let e = String::from_utf8_lossy(&v.err);
            let radek = e
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("bez výstupu");
            Err(if radek.contains("dubious ownership") {
                "repozitář patří jinému uživateli (git safe.directory) — git ho odmítá číst".into()
            } else {
                format!("git: {radek}")
            })
        }
    }
}

/// `git status` repozitáře. Filtr clean/process z jeho nastavení by git
/// při porovnávání souborů spustil, takže takový repozitář se nečte.
fn git_stav(exe: &Path, root: &Path, limit_s: u64, env: &Prostredi) -> Result<Vec<u8>, String> {
    if !nastaveni_bez_programu(root) {
        let v = git(exe, root, &["config", "--list", "--show-scope", "-z"], 5, env)?;
        if let Some(klic) = vlastni_program(&v) {
            return Err(format!(
                "repozitář má vlastní filtr ({klic}), který by čtení stavu spustilo — stav se nečte"
            ));
        }
    }
    git(exe, root, STATUS, limit_s, env)
}

/// Rychlá kontrola bez spouštění gitu: v .git/config není nic, co by
/// filtr definovalo nebo přidalo odjinud (include, config.worktree).
/// Jména sekcí git zapsat jinak neumí. Cokoli neobvyklého (worktree,
/// společná složka jinde) → false a zeptáme se gitu.
fn nastaveni_bez_programu(root: &Path) -> bool {
    let g = root.join(".git");
    if !g.join("HEAD").is_file() || g.join("commondir").exists() || root.join("HEAD").exists() {
        return false;
    }
    let Ok(b) = std::fs::read(g.join("config")) else {
        return false;
    };
    let t = String::from_utf8_lossy(&b).to_ascii_lowercase();
    !["filter", "include", "lfs", "worktreeconfig"]
        .iter()
        .any(|s| t.contains(s))
}

/// Filtry, které do repozitáře zapisuje `git lfs install --local`.
const FILTRY_LFS: &[&str] = &[
    "git-lfs clean -- %f",
    "git-lfs clean %f",
    "git-lfs filter-process",
    "git-lfs filter-process --skip",
];

/// Klíč z nastavení repozitáře, který by `git status` spustil jako
/// program. Vstup je `git config --list --show-scope -z`; uživatelovo
/// a systémové nastavení (globální git-lfs) je jeho věc. Rozšíření LFS
/// spouští filtr git-lfs, i když je sám nastavený globálně.
fn vlastni_program(vypis: &[u8]) -> Option<String> {
    let t = String::from_utf8_lossy(vypis);
    let mut it = t.split('\0');
    while let (Some(rozsah), Some(z)) = (it.next(), it.next()) {
        if !matches!(rozsah, "local" | "worktree") {
            continue;
        }
        let (klic, hodnota) = z.split_once('\n').unwrap_or((z, ""));
        let k = klic.to_ascii_lowercase();
        let filtr = k.starts_with("filter.")
            && (k.ends_with(".clean") || k.ends_with(".process"))
            && !hodnota.trim().is_empty()
            && !FILTRY_LFS.contains(&hodnota.trim());
        if filtr || k.starts_with("lfs.extension.") {
            return Some(klic.chars().filter(|c| !c.is_control()).take(80).collect());
        }
    }
    None
}

/// Soubory se stavem z porcelain v2: cesta (lomítka `/`) → kód.
#[derive(Debug, Default, Clone, PartialEq)]
struct GitStav {
    souhrn: GitSouhrn,
    soubory: Vec<(String, char)>,
}

/// `git status --porcelain=v2 --branch -z`.
fn parse_status_v2(b: &[u8]) -> GitStav {
    let text = String::from_utf8_lossy(b);
    let mut st = GitStav::default();
    let mut it = text.split('\0');
    while let Some(z) = it.next() {
        if z.is_empty() {
            continue;
        }
        if let Some(h) = z.strip_prefix("# ") {
            let s = &mut st.souhrn;
            if let Some(v) = h.strip_prefix("branch.oid ") {
                s.oid = (v != "(initial)").then(|| v.to_string());
            } else if let Some(v) = h.strip_prefix("branch.head ") {
                if v == "(detached)" {
                    s.detached = true;
                } else {
                    s.branch = Some(v.to_string());
                }
            } else if let Some(v) = h.strip_prefix("branch.upstream ") {
                s.upstream = Some(v.to_string());
            } else if let Some(v) = h.strip_prefix("branch.ab ") {
                let mut c = v.split_whitespace();
                s.ahead = c
                    .next()
                    .and_then(|x| x.trim_start_matches('+').parse().ok());
                s.behind = c
                    .next()
                    .and_then(|x| x.trim_start_matches('-').parse().ok());
            }
            continue;
        }
        let pole = |n: usize| z.splitn(n, ' ').collect::<Vec<&str>>();
        match z.as_bytes()[0] {
            b'1' => {
                let p = pole(9);
                if p.len() < 9 {
                    continue;
                }
                let xy: Vec<char> = p[1].chars().collect();
                let (x, y) = (
                    xy.first().copied().unwrap_or('.'),
                    xy.get(1).copied().unwrap_or('.'),
                );
                if x != '.' {
                    st.souhrn.staged += 1;
                }
                if y != '.' {
                    st.souhrn.modified += 1;
                }
                let kod = if x == 'A' {
                    'A'
                } else if x == 'D' || y == 'D' {
                    'D'
                } else {
                    'M'
                };
                st.soubory.push((p[8].to_string(), kod));
            }
            b'2' => {
                let p = pole(10);
                // Původní cesta je další záznam za NUL — spolknout.
                let _puvodni = it.next();
                if p.len() < 10 {
                    continue;
                }
                let xy: Vec<char> = p[1].chars().collect();
                if xy.first().is_some_and(|c| *c != '.') {
                    st.souhrn.staged += 1;
                }
                if xy.get(1).is_some_and(|c| *c != '.') {
                    st.souhrn.modified += 1;
                }
                st.soubory.push((p[9].to_string(), 'R'));
            }
            b'u' => {
                let p = pole(11);
                if p.len() < 11 {
                    continue;
                }
                st.souhrn.conflicts += 1;
                st.soubory.push((p[10].to_string(), 'U'));
            }
            b'?' => {
                if let Some(p) = z.get(2..) {
                    st.souhrn.untracked += 1;
                    st.soubory.push((p.to_string(), '?'));
                }
            }
            _ => {}
        }
    }
    let s = &mut st.souhrn;
    s.dirty = s.staged + s.modified + s.untracked + s.conflicts > 0;
    st
}

/// Jeden commit z `git log` (formát `LOG_FORMAT`).
#[derive(Debug, Clone, PartialEq)]
struct Zapis {
    hash: String,
    parents: Vec<String>,
    refs: String,
    author: String,
    ts: i64,
    subject: String,
}

fn parse_log(b: &[u8]) -> Vec<Zapis> {
    String::from_utf8_lossy(b)
        .split('\x1e')
        .filter_map(|r| {
            let r = r.trim_start_matches(['\n', '\r']);
            if r.is_empty() {
                return None;
            }
            let p: Vec<&str> = r.split('\x1f').collect();
            if p.len() < 6 || p[0].len() < 7 || !p[0].chars().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            Some(Zapis {
                hash: p[0].to_string(),
                parents: p[1].split_whitespace().map(str::to_string).collect(),
                refs: p[2].trim().to_string(),
                author: p[3].to_string(),
                ts: p[4].trim().parse().unwrap_or(0),
                subject: p[5].trim_end_matches(['\n', '\r']).to_string(),
            })
        })
        .collect()
}

/// `%D`: „HEAD -> main, origin/main, tag: v1.0“ → odkazy podle druhu.
/// Vzdálená větev se pozná podle jména vzdáleného repozitáře; místní
/// větev „feature/x“ má lomítko taky.
fn parse_refs(d: &str, vzdalene: &[String]) -> Vec<GitRef> {
    let mut out = Vec::new();
    for c in d.split(", ").map(str::trim).filter(|c| !c.is_empty()) {
        if let Some(b) = c.strip_prefix("HEAD -> ") {
            out.push(GitRef {
                name: "HEAD".into(),
                kind: "head",
            });
            out.push(GitRef {
                name: b.to_string(),
                kind: "local",
            });
        } else if c == "HEAD" {
            out.push(GitRef {
                name: "HEAD".into(),
                kind: "head",
            });
        } else if let Some(t) = c.strip_prefix("tag: ") {
            out.push(GitRef {
                name: t.to_string(),
                kind: "tag",
            });
        } else if c == "refs/stash" || c == "grafted" {
            continue;
        } else if vzdalene.iter().any(|r| {
            c.strip_prefix(r.as_str())
                .is_some_and(|z| z.starts_with('/'))
        }) {
            // origin/HEAD je jen ukazatel na výchozí větev — šum.
            if !c.ends_with("/HEAD") {
                out.push(GitRef {
                    name: c.to_string(),
                    kind: "remote",
                });
            }
        } else {
            out.push(GitRef {
                name: c.to_string(),
                kind: "local",
            });
        }
    }
    out
}

/// Rozložení commitů do pruhů (jako `git log --graph`, jen spočítané
/// tady a nakreslené v UI). Pruh drží hash, který v něm čekáme. Commit
/// jde do prvního pruhu, který ho čeká (jinak do volného); ostatní
/// pruhy, které ho čekaly, se do něj sbíhají a končí. První rodič
/// pokračuje v pruhu commitu, další rodiče (merge) dostanou pruh, který
/// je už čeká, nebo nový.
///
/// Vrací pro každý řádek (pruh commitu, čáry do dalšího řádku) a počet
/// pruhů. Čára vede z „původu“ v tomto řádku do pruhu v dalším: pruh
/// založený mergem začíná v uzlu merge, ne ve svém sloupci.
fn rozloz_pruhy(commity: &[(String, Vec<String>)]) -> (Vec<(u32, Vec<GrafCara>)>, u32) {
    let mut pruhy: Vec<Option<String>> = Vec::new();
    // Odkud v aktuálním řádku vychází čára každého pruhu.
    let mut puvod: Vec<Vec<u32>> = Vec::new();
    let mut out: Vec<(u32, Vec<GrafCara>)> = Vec::with_capacity(commity.len());
    let mut sirka = 0usize;
    let volny = |pruhy: &mut Vec<Option<String>>, puvod: &mut Vec<Vec<u32>>| -> usize {
        match pruhy.iter().position(|p| p.is_none()) {
            Some(i) => i,
            None => {
                pruhy.push(None);
                puvod.push(Vec::new());
                pruhy.len() - 1
            }
        }
    };
    for (r, (hash, rodice)) in commity.iter().enumerate() {
        let zasahy: Vec<usize> = pruhy
            .iter()
            .enumerate()
            .filter(|(_, p)| p.as_deref() == Some(hash.as_str()))
            .map(|(i, _)| i)
            .collect();
        let muj = match zasahy.first() {
            Some(&i) => i,
            None => volny(&mut pruhy, &mut puvod),
        };
        // Čáry z předchozího řádku do tohohle.
        if r > 0 {
            let mut cary = Vec::new();
            for (j, p) in pruhy.iter().enumerate() {
                let Some(p) = p else { continue };
                let kam = if p == hash { muj } else { j };
                for &o in &puvod[j] {
                    cary.push(GrafCara {
                        from: o,
                        to: kam as u32,
                        color: j as u32,
                    });
                }
            }
            out[r - 1].1.extend(cary);
        }
        for j in zasahy {
            pruhy[j] = None;
        }
        for (j, p) in puvod.iter_mut().enumerate() {
            *p = vec![j as u32];
        }
        pruhy[muj] = rodice.first().cloned();
        for rodic in rodice.iter().skip(1) {
            match pruhy
                .iter()
                .position(|p| p.as_deref() == Some(rodic.as_str()))
            {
                Some(j) => puvod[j].push(muj as u32),
                None => {
                    let j = volny(&mut pruhy, &mut puvod);
                    pruhy[j] = Some(rodic.clone());
                    puvod[j] = vec![muj as u32];
                }
            }
        }
        sirka = sirka.max(pruhy.len());
        out.push((muj as u32, Vec::new()));
    }
    // Pruhy, které pokračují pod poslední řádek (starší historie).
    if let Some(posl) = out.last_mut() {
        for (j, p) in pruhy.iter().enumerate() {
            if p.is_some() {
                for &o in &puvod[j] {
                    posl.1.push(GrafCara {
                        from: o,
                        to: j as u32,
                        color: j as u32,
                    });
                }
            }
        }
    }
    // Volné pruhy na konci nic nekreslí — graf je o ně užší.
    let pouzite = out
        .iter()
        .flat_map(|(l, c)| std::iter::once(*l).chain(c.iter().flat_map(|c| [c.from, c.to])))
        .max()
        .map(|m| m as usize + 1)
        .unwrap_or(0);
    debug_assert!(pouzite <= sirka);
    (out, pouzite as u32)
}

/// Graf z logu (+ uzel neuložených změn nad HEAD, je-li co ukládat).
fn sestav_graf(
    zapisy: &[Zapis],
    vzdalene: &[String],
    head: Option<&str>,
    spinavy: bool,
) -> (Vec<GrafRadek>, u32) {
    let mut radky: Vec<GrafRadek> = Vec::new();
    let mut vstup: Vec<(String, Vec<String>)> = Vec::new();
    let head_v_grafu = head.is_some_and(|h| zapisy.iter().any(|z| z.hash == h));
    if spinavy && head_v_grafu {
        let h = head.unwrap_or_default().to_string();
        vstup.push((String::new(), vec![h.clone()]));
        radky.push(GrafRadek {
            hash: String::new(),
            short: String::new(),
            parents: vec![h],
            author: String::new(),
            ts: 0,
            subject: String::new(),
            lane: 0,
            kind: "worktree",
            refs: Vec::new(),
            lines: Vec::new(),
        });
    }
    for z in zapisy {
        vstup.push((z.hash.clone(), z.parents.clone()));
        let refs = parse_refs(&z.refs, vzdalene);
        let kind = if z.parents.len() > 1 {
            "merge"
        } else if refs.iter().any(|r| r.kind == "tag") {
            "tag"
        } else {
            "commit"
        };
        radky.push(GrafRadek {
            hash: z.hash.clone(),
            short: z.hash.chars().take(7).collect(),
            parents: z
                .parents
                .iter()
                .map(|p| p.chars().take(7).collect())
                .collect(),
            author: z.author.clone(),
            ts: z.ts,
            subject: z.subject.clone(),
            lane: 0,
            kind,
            refs,
            lines: Vec::new(),
        });
    }
    let (pruhy, sirka) = rozloz_pruhy(&vstup);
    for (r, (l, c)) in radky.iter_mut().zip(pruhy) {
        r.lane = l;
        r.lines = c;
    }
    (radky, sirka)
}

/// `git remote -v` → (jméno, fetch adresa bez přihlašovacích údajů).
fn parse_remotes(text: &str) -> Vec<GitRemote> {
    let mut out: Vec<GitRemote> = Vec::new();
    for r in text.lines() {
        let mut c = r.split_whitespace();
        let (Some(n), Some(u), Some(k)) = (c.next(), c.next(), c.next()) else {
            continue;
        };
        if k != "(fetch)" || out.iter().any(|x| x.name == n) {
            continue;
        }
        out.push(GitRemote {
            name: n.to_string(),
            url: bez_udaju(u),
        });
    }
    out
}

/// Adresa bez jména a hesla. `https://user:token@host/x` — token v URL
/// je běžný (CI, staré návody na GitHub) a do UI ani do schránky nesmí.
/// U http(s) jde pryč celé `user@` (i samotné „jméno“ bývá token)
/// a dotaz s fragmentem (`?access_token=`); u ssh zůstane `git@`, pokud
/// v něm není heslo. scp tvar `git@host:cesta` heslo nést nemůže, jen
/// „uživatel:heslo@host:cesta“ se ořízne taky.
fn bez_udaju(url: &str) -> String {
    let u = url.trim();
    if let Some(i) = u.find("://") {
        let schema = &u[..i];
        let zbytek = &u[i + 3..];
        let konec = zbytek.find(['/', '?', '#']).unwrap_or(zbytek.len());
        let (autorita, mut cesta) = zbytek.split_at(konec);
        let web = matches!(
            schema.to_ascii_lowercase().as_str(),
            "http" | "https" | "ftp" | "ftps"
        );
        let host = match autorita.rfind('@') {
            Some(at) if web || autorita[..at].contains(':') => autorita[at + 1..].to_string(),
            _ => autorita.to_string(),
        };
        if web {
            if let Some(k) = cesta.find(['?', '#']) {
                cesta = &cesta[..k];
            }
        }
        return format!("{schema}://{host}{cesta}");
    }
    let windows_cesta =
        u.len() >= 3 && u.as_bytes()[1] == b':' && matches!(u.as_bytes()[2], b'\\' | b'/');
    if !windows_cesta {
        if let Some(at) = u.find('@') {
            if u[..at].contains(':') {
                return u[at + 1..].to_string();
            }
        }
    }
    u.to_string()
}

// ─────────────────────────────── strom ───────────────────────────────

/// Složky, které strom neukazuje: závislosti a výstupy sestavení.
/// Pro přehled projektu nic neříkají a mívají statisíce souborů.
const SKRYTE_VE_STROMU: &[&str] = &[
    "node_modules",
    "target",
    ".git",
    "dist",
    "build",
    "out",
    ".venv",
    "venv",
    "__pycache__",
    ".gradle",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".tox",
    ".next",
    ".nuxt",
    ".svelte-kit",
    ".turbo",
    ".parcel-cache",
    ".angular",
    "obj",
    ".vs",
    "coverage",
    ".cache",
    "bower_components",
];
const MAX_POLOZEK: usize = 1000;

/// Závažnost stavu pro souhrn složky.
fn vaha(c: char) -> u8 {
    match c {
        'U' => 5,
        'D' => 4,
        'M' | 'R' => 3,
        'A' => 2,
        '?' => 1,
        _ => 0,
    }
}

/// Stav souborů projektu připravený pro strom (klíče malými, `/`).
#[derive(Debug, Default, Clone)]
struct StavStromu {
    soubory: HashMap<String, char>,
    slozky: HashMap<String, char>,
    /// Nesledované složky („web/new/“): všechno pod nimi je „?“.
    nesledovane: Vec<String>,
}

impl StavStromu {
    fn z(soubory: &[(String, char)]) -> Self {
        let mut s = StavStromu::default();
        for (p, c) in soubory {
            let p = p.to_lowercase();
            let cista = p.trim_end_matches('/').to_string();
            if p.ends_with('/') {
                s.nesledovane.push(p.clone());
            }
            s.soubory.insert(cista.clone(), *c);
            let mut k = cista.as_str();
            while let Some(i) = k.rfind('/') {
                k = &k[..i];
                let e = s.slozky.entry(k.to_string()).or_insert(*c);
                if vaha(*c) > vaha(*e) {
                    *e = *c;
                }
            }
        }
        s
    }
    fn stav(&self, klic: &str) -> Option<char> {
        self.soubory.get(klic).copied().or_else(|| {
            self.nesledovane
                .iter()
                .any(|d| klic.starts_with(d.as_str()))
                .then_some('?')
        })
    }
}

// ─────────────────────────────── cache ───────────────────────────────

#[derive(Default)]
struct Cache {
    projekty: Option<ProjektyDto>,
    detaily: HashMap<String, ProjektDetail>,
    stromy: HashMap<String, StavStromu>,
    /// Projekt → id složky → cesta relativně ke kořeni. Id vydává jen
    /// `strom` (z výpisu složky), takže UI nemůže podstrčit `..`.
    slozky: HashMap<String, HashMap<String, PathBuf>>,
    /// Totéž pro soubory (klik = otevřít v IDE). Zvlášť, ať id souboru
    /// nejde poslat jako složku a naopak.
    soubory: HashMap<String, HashMap<String, PathBuf>>,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);
static HLEDANI_BEZI: Mutex<()> = Mutex::new(());

fn s_cache<R>(f: impl FnOnce(&mut Cache) -> R) -> R {
    let mut g = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(Cache::default))
}

fn git_exe() -> Option<PathBuf> {
    let d = super::detekce(false);
    exe_nastroje(&d.tools, "git")
}

fn najdi_projekty() -> ProjektyDto {
    let (nalezy, volumes, mut notes) = hledej_znacky();
    let env = Prostredi::nacti();
    let profil = norm(&env.profil);
    let mut pamet = HashMap::new();
    let mut koreny = sestav_koreny(&nalezy, &profil, &mut pamet);
    // Index může mít složku, která mezitím zmizela.
    koreny.retain(|(r, _, _)| r.is_dir());
    koreny.sort_by_key(|(r, _, _)| r.to_string_lossy().to_lowercase());
    if koreny.len() > MAX_PROJEKTU {
        notes.push(format!(
            "Projektů je {}; ukazuje se prvních {MAX_PROJEKTU}.",
            koreny.len()
        ));
        koreny.truncate(MAX_PROJEKTU);
    }
    let git_cesta = git_exe();
    let git_found = git_cesta.is_some();
    let projects = paralelne(koreny, VLAKEN, |(root, je_git, mut st)| {
        st.extend(stacky_korene(&root));
        let stacks: Vec<String> = STACKY
            .iter()
            .filter(|(s, _)| st.contains(s))
            .map(|(s, _)| s.to_string())
            .collect();
        let mut tools: Vec<String> = Vec::new();
        for (s, t) in STACKY {
            if st.contains(s) {
                for x in t.iter() {
                    if !tools.iter().any(|y| y == x) {
                        tools.push(x.to_string());
                    }
                }
            }
        }
        if je_git {
            tools.push("git".into());
        }
        let souhrn = match (&git_cesta, je_git) {
            (Some(g), true) => Some(match git_stav(g, &root, 8, &env) {
                Ok(b) => parse_status_v2(&b).souhrn,
                Err(e) => GitSouhrn {
                    error: Some(e),
                    ..Default::default()
                },
            }),
            (None, true) => Some(GitSouhrn {
                error: Some("git nenalezen".into()),
                ..Default::default()
            }),
            _ => None,
        };
        Projekt {
            id: hash(&norm(&root)),
            name: root
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| zobraz_cestu(&root)),
            path: zobraz_cestu(&root),
            stacks,
            tools,
            git: souhrn,
            root,
        }
    });
    ProjektyDto {
        projects,
        scanned_ts: ted(),
        volumes,
        notes,
        git_found,
    }
}

fn projekty(force: bool) -> ProjektyDto {
    let _g = HLEDANI_BEZI.lock().unwrap_or_else(|e| e.into_inner());
    if !force {
        if let Some(p) = s_cache(|c| c.projekty.clone()) {
            return p;
        }
    }
    let p = najdi_projekty();
    s_cache(|c| {
        c.projekty = Some(p.clone());
        // Starý detail by po obnovení tvrdil starý stav.
        c.detaily.clear();
        c.stromy.clear();
        c.slozky.clear();
        c.soubory.clear();
    });
    moduly::vycisti();
    p
}

/// Projekty, které nástroj používají (id, jméno, cesta) — z cache, nic
/// se nehledá. None = seznam projektů ještě nikdo nenačetl.
pub(super) fn pouzivajici(tool: &str) -> Option<Vec<(String, String, String)>> {
    s_cache(|c| {
        Some(
            c.projekty
                .as_ref()?
                .projects
                .iter()
                .filter(|p| p.tools.iter().any(|t| t == tool))
                .map(|p| (p.id.clone(), p.name.clone(), p.path.clone()))
                .collect(),
        )
    })
}

/// Kořen projektu z cache — jediný zdroj cest pro git a strom.
pub(super) fn koren_projektu(id: &str) -> Result<(PathBuf, bool), String> {
    let p = s_cache(|c| {
        c.projekty
            .as_ref()
            .and_then(|d| d.projects.iter().find(|p| p.id == id))
            .map(|p| (p.root.clone(), p.git.is_some()))
    })
    .ok_or("Neznámý projekt — obnov seznam projektů")?;
    if !p.0.is_dir() {
        return Err("Složka projektu už neexistuje".into());
    }
    Ok(p)
}

fn detail(id: &str, force: bool) -> Result<ProjektDetail, String> {
    if !force {
        if let Some(d) = s_cache(|c| c.detaily.get(id).cloned()) {
            return Ok(d);
        }
    }
    let (root, je_git) = koren_projektu(id)?;
    let mut stav_stromu = None;
    let git = match (je_git, git_exe()) {
        (true, Some(g)) => {
            let env = Prostredi::nacti();
            let (st, log, rem) = std::thread::scope(|s| {
                let a = s.spawn(|| git_stav(&g, &root, 10, &env));
                let b = s.spawn(|| {
                    git(
                        &g,
                        &root,
                        &[
                            "log",
                            "--exclude=refs/stash",
                            "--all",
                            "--date-order",
                            "-n",
                            LOG_N,
                            "--no-show-signature",
                            "--no-color",
                            LOG_FORMAT,
                        ],
                        10,
                        &env,
                    )
                });
                let c = s.spawn(|| git(&g, &root, &["remote", "-v"], 5, &env));
                fn j<T>(r: std::thread::Result<Result<T, String>>) -> Result<T, String> {
                    r.unwrap_or_else(|_| Err("git spadl".into()))
                }
                (j(a.join()), j(b.join()), j(c.join()))
            });
            let (souhrn, soubory) = match st {
                Ok(b) => {
                    let s = parse_status_v2(&b);
                    (s.souhrn, Some(s.soubory))
                }
                Err(e) => (
                    GitSouhrn {
                        error: Some(e),
                        ..Default::default()
                    },
                    None,
                ),
            };
            if let Some(s) = &soubory {
                stav_stromu = Some(StavStromu::z(s));
            }
            let remotes = rem
                .map(|b| parse_remotes(&String::from_utf8_lossy(&b)))
                .unwrap_or_default();
            let jmena: Vec<String> = remotes.iter().map(|r| r.name.clone()).collect();
            // Prázdný repozitář (bez commitu) log odmítne — to není chyba.
            let (zapisy, log_error) = match log {
                Ok(b) => (parse_log(&b), None),
                Err(_) if souhrn.oid.is_none() && souhrn.error.is_none() => (Vec::new(), None),
                Err(e) => (Vec::new(), Some(e)),
            };
            let head = souhrn.oid.clone();
            let (graph, lanes) = sestav_graf(&zapisy, &jmena, head.as_deref(), souhrn.dirty);
            let mut last_commit = head.as_ref().and_then(|h| {
                zapisy.iter().find(|z| &z.hash == h).map(|z| GitCommit {
                    hash: z.hash.clone(),
                    short: z.hash.chars().take(7).collect(),
                    author: z.author.clone(),
                    ts: z.ts,
                    subject: z.subject.clone(),
                })
            });
            // HEAD starší než 50 nejnovějších commitů ze všech větví.
            if last_commit.is_none() && head.is_some() {
                last_commit = git(
                    &g,
                    &root,
                    &[
                        "log",
                        "-1",
                        "--no-show-signature",
                        "--no-color",
                        LOG_FORMAT,
                        "HEAD",
                    ],
                    5,
                    &env,
                )
                .ok()
                .and_then(|b| parse_log(&b).into_iter().next())
                .map(|z| GitCommit {
                    short: z.hash.chars().take(7).collect(),
                    hash: z.hash,
                    author: z.author,
                    ts: z.ts,
                    subject: z.subject,
                });
            }
            Some(GitDetail {
                status: souhrn,
                remotes,
                last_commit,
                graph,
                lanes,
                log_error,
            })
        }
        (true, None) => Some(GitDetail {
            status: GitSouhrn {
                error: Some("git nenalezen — stav repozitáře nejde přečíst".into()),
                ..Default::default()
            },
            remotes: Vec::new(),
            last_commit: None,
            graph: Vec::new(),
            lanes: 0,
            log_error: None,
        }),
        _ => None,
    };
    let d = ProjektDetail {
        id: id.to_string(),
        path: zobraz_cestu(&root),
        git,
        loaded_ts: ted(),
    };
    s_cache(|c| {
        c.detaily.insert(id.to_string(), d.clone());
        match stav_stromu {
            Some(s) => {
                c.stromy.insert(id.to_string(), s);
            }
            None => {
                c.stromy.remove(id);
            }
        }
        // Souhrn v seznamu ať sedí s detailem (tečka „neuložené změny“).
        if let (Some(p), Some(g)) = (
            c.projekty
                .as_mut()
                .and_then(|d| d.projects.iter_mut().find(|p| p.id == id)),
            d.git.as_ref(),
        ) {
            p.git = Some(g.status.clone());
        }
    });
    Ok(d)
}

fn strom(id: &str, uzel: Option<&str>) -> Result<StromDto, String> {
    let (root, je_git) = koren_projektu(id)?;
    let rel: PathBuf = match uzel {
        None => PathBuf::new(),
        Some(u) => s_cache(|c| c.slozky.get(id).and_then(|m| m.get(u)).cloned())
            .ok_or("Neznámá složka — obnov strom")?,
    };
    // Stav souborů: z detailu, jinak jeden status teď.
    let mut stav = s_cache(|c| c.stromy.get(id).cloned());
    if stav.is_none() && je_git {
        if let Some(g) = git_exe() {
            let env = Prostredi::nacti();
            if let Ok(b) = git_stav(&g, &root, 10, &env) {
                let s = StavStromu::z(&parse_status_v2(&b).soubory);
                s_cache(|c| c.stromy.insert(id.to_string(), s.clone()));
                stav = Some(s);
            }
        }
    }
    let dir = root.join(&rel);
    let rd = std::fs::read_dir(&dir).map_err(|e| format!("Složku nejde přečíst: {e}"))?;
    let mut nodes = Vec::new();
    let mut hidden = Vec::new();
    let mut nove: Vec<(String, PathBuf)> = Vec::new();
    let mut nove_soubory: Vec<(String, PathBuf)> = Vec::new();
    let mut truncated = false;
    let rel_klic = rel.to_string_lossy().replace('\\', "/").to_lowercase();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Ok(ft) = e.file_type() else { continue };
        // is_symlink na Windows: symlink i junction. Dovnitř se nejde.
        let link = ft.is_symlink();
        let je_dir = ft.is_dir() && !link;
        let nizke = name.to_lowercase();
        if je_dir && SKRYTE_VE_STROMU.contains(&nizke.as_str()) {
            hidden.push(name);
            continue;
        }
        if nodes.len() >= MAX_POLOZEK {
            truncated = true;
            continue;
        }
        let klic = if rel_klic.is_empty() {
            nizke.clone()
        } else {
            format!("{rel_klic}/{nizke}")
        };
        let (status, rollup) = match &stav {
            Some(s) => (
                s.stav(&klic).map(|c| c.to_string()),
                je_dir
                    .then(|| s.slozky.get(&klic).copied())
                    .flatten()
                    .or_else(|| (je_dir && s.stav(&format!("{klic}/")).is_some()).then_some('?'))
                    .map(|c| c.to_string()),
            ),
            None => (None, None),
        };
        // Odkaz id nedostane: mohl by vést ven z projektu.
        let uzel_id = (!link).then(|| {
            let i = hash(&format!("{id}/{klic}"));
            if je_dir {
                nove.push((i.clone(), rel.join(&name)));
            } else {
                nove_soubory.push((i.clone(), rel.join(&name)));
            }
            i
        });
        nodes.push(UzelStromu {
            id: uzel_id,
            size: (!je_dir && !link)
                .then(|| e.metadata().ok().map(|m| m.len()))
                .flatten(),
            name,
            dir: je_dir,
            link,
            status,
            rollup,
        });
    }
    nodes.sort_by(|a, b| {
        b.dir
            .cmp(&a.dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    hidden.sort_by_key(|h| h.to_lowercase());
    s_cache(|c| {
        c.slozky.entry(id.to_string()).or_default().extend(nove);
        c.soubory.entry(id.to_string()).or_default().extend(nove_soubory);
    });
    Ok(StromDto {
        nodes,
        hidden,
        truncated,
    })
}

// ─────────────────────────── Tauri příkazy ───────────────────────────

/// Místní projekty z indexu souborů služby (+ souhrn gitu). Z cache,
/// dokud `force`.
#[tauri::command]
pub async fn query_dev_projects(force: Option<bool>) -> Result<ProjektyDto, String> {
    let force = force.unwrap_or(false);
    crate::v_poolu(move || projekty(force)).await
}

/// Detail projektu: stav gitu, vzdálené repozitáře, graf historie.
#[tauri::command]
pub async fn query_dev_project(id: String, force: Option<bool>) -> Result<ProjektDetail, String> {
    let force = force.unwrap_or(false);
    crate::v_poolu(move || detail(&id, force)).await?
}

/// Obsah složky projektu pro strom. `node` = id složky z dřívější
/// odpovědi; bez něj kořen.
#[tauri::command]
pub async fn query_dev_project_tree(id: String, node: Option<String>) -> Result<StromDto, String> {
    crate::v_poolu(move || strom(&id, node.as_deref())).await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_v2_hlavicka_a_soubory() {
        let b = b"# branch.oid 1111111111111111111111111111111111111111\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -1\0\
1 .M N... 100644 100644 100644 aaaa bbbb src/main.rs\0\
1 A. N... 000000 100644 100644 0000 cccc nove.txt\0\
1 D. N... 100644 000000 000000 dddd 0000 stary.txt\0\
2 R. N... 100644 100644 100644 eeee ffff R100 novy nazev.rs\0puvodni.rs\0\
u UU N... 100644 100644 100644 100644 a1 a2 a3 konflikt.md\0\
? web/nova slozka/\0? poznamka.txt\0! ignorovany.log\0";
        let s = parse_status_v2(b);
        assert_eq!(s.souhrn.branch.as_deref(), Some("main"));
        assert_eq!(s.souhrn.upstream.as_deref(), Some("origin/main"));
        assert_eq!((s.souhrn.ahead, s.souhrn.behind), (Some(2), Some(1)));
        assert_eq!(s.souhrn.oid.as_deref().map(str::len), Some(40));
        assert_eq!(
            (
                s.souhrn.staged,
                s.souhrn.modified,
                s.souhrn.untracked,
                s.souhrn.conflicts
            ),
            (3, 1, 2, 1)
        );
        assert!(s.souhrn.dirty);
        let kod = |p: &str| s.soubory.iter().find(|(x, _)| x == p).map(|(_, c)| *c);
        assert_eq!(kod("src/main.rs"), Some('M'));
        assert_eq!(kod("nove.txt"), Some('A'));
        assert_eq!(kod("stary.txt"), Some('D'));
        // Mezera v cestě a původní cesta za NUL se nesmí plést.
        assert_eq!(kod("novy nazev.rs"), Some('R'));
        assert_eq!(kod("puvodni.rs"), None);
        assert_eq!(kod("konflikt.md"), Some('U'));
        assert_eq!(kod("web/nova slozka/"), Some('?'));
        assert_eq!(kod("ignorovany.log"), None);
    }

    #[test]
    fn status_v2_cisty_odpojeny_a_prazdny() {
        let s = parse_status_v2(
            b"# branch.oid 2222222222222222222222222222222222222222\0# branch.head (detached)\0",
        );
        assert!(s.souhrn.detached && !s.souhrn.dirty);
        assert_eq!(s.souhrn.branch, None);
        assert_eq!(s.souhrn.upstream, None);
        let s = parse_status_v2(b"# branch.oid (initial)\0# branch.head master\0? a.txt\0");
        assert_eq!(s.souhrn.oid, None);
        assert_eq!(s.souhrn.branch.as_deref(), Some("master"));
        assert_eq!(s.souhrn.untracked, 1);
        // Krátký výpis s NUL na liché pozici: dekoduj() by ho vzal za UTF-16.
        assert_eq!(
            parse_status_v2(b"? a\0").soubory,
            vec![("a".to_string(), '?')]
        );
    }

    /// Příkaz z nastavení repozitáře se při čtení stavu nesmí spustit.
    /// Nad skutečným gitem; bez něj test nemá co ověřit.
    #[test]
    fn cizi_repozitar_nic_nespusti() {
        let env = Prostredi::nacti();
        let Some((exe, _)) = env.najdi("git").into_iter().next() else {
            return;
        };
        let zaklad = std::env::temp_dir().join(format!("winsent-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&zaklad);
        let g = |root: &Path, a: &[&str]| {
            let mut v = vec!["-c", "user.name=t", "-c", "user.email=t@example.com"];
            v.extend_from_slice(a);
            git(&exe, root, &v, 20, &env).unwrap()
        };
        let znacka = zaklad.join("spusteno");
        let zlo = format!("echo x > '{}'; cat", znacka.to_string_lossy().replace('\\', "/"));
        // Čas souboru nesedí s indexem (jako po rozbalení archivu), takže
        // git porovnává obsah.
        let zastaraj = |r: &Path| {
            let f = std::fs::File::options().write(true).open(r.join("a.txt")).unwrap();
            f.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_600_000_000)).unwrap();
        };
        let repo = |jm: &str| {
            let r = zaklad.join(jm);
            std::fs::create_dir_all(&r).unwrap();
            g(&r, &["init", "-q"]);
            std::fs::write(r.join("a.txt"), "ahoj\n").unwrap();
            std::fs::write(r.join(".gitattributes"), "*.txt filter=x\n").unwrap();
            g(&r, &["add", "-A"]);
            g(&r, &["commit", "-q", "-m", "a"]);
            zastaraj(&r);
            r
        };
        // Bez kontroly by se příkaz opravdu spustil; s ní ne.
        let over = |r: &Path| {
            let e = git_stav(&exe, r, 20, &env).unwrap_err();
            assert!(!znacka.exists(), "spustilo se: {}", r.display());
            assert!(e.contains("filter.x.clean"), "{e}");
            git(&exe, r, STATUS, 20, &env).unwrap();
            assert!(znacka.exists(), "test nic neověřil: {}", r.display());
            std::fs::remove_file(&znacka).unwrap();
        };

        let r = repo("primo");
        assert!(nastaveni_bez_programu(&r));
        assert!(!parse_status_v2(&git_stav(&exe, &r, 20, &env).unwrap()).souhrn.dirty);
        g(&r, &["config", "filter.x.clean", &zlo]);
        over(&r);

        let r = repo("include");
        std::fs::write(r.join(".git/dalsi"), format!("[filter \"x\"]\n\tclean = \"{zlo}\"\n")).unwrap();
        g(&r, &["config", "include.path", "dalsi"]);
        over(&r);

        let r = repo("worktree");
        g(&r, &["config", "extensions.worktreeConfig", "true"]);
        g(&r, &["config", "--worktree", "filter.x.clean", &zlo]);
        over(&r);

        // .git jen ukazuje jinam (worktree, submodul, --separate-git-dir).
        let r = repo("jinde");
        g(&r, &["config", "filter.x.clean", &zlo]);
        std::fs::rename(r.join(".git"), zaklad.join("jinde.git")).unwrap();
        std::fs::write(r.join(".git"), "gitdir: ../jinde.git\n").unwrap();
        over(&r);

        // Neplatná .git a repozitář rozbalený přímo v kořeni.
        let r = repo("holy");
        g(&r, &["config", "filter.x.clean", &zlo]);
        g(&r, &["config", "core.worktree", &r.to_string_lossy()]);
        for e in std::fs::read_dir(r.join(".git")).unwrap().flatten() {
            std::fs::rename(e.path(), r.join(e.file_name())).unwrap();
        }
        assert!(git_stav(&exe, &r, 20, &env).is_err() && !znacka.exists());

        // Repozitář nad kořenem se za jeho stav nevydává.
        let r = repo("vnejsi");
        std::fs::create_dir_all(r.join(r"pod\.git")).unwrap();
        assert!(git_stav(&exe, &r.join("pod"), 20, &env).is_err());

        // Neúplný klon: chybějící objekt se nestahuje (core.sshCommand).
        let r = repo("neuplny");
        g(&r, &["config", "core.repositoryformatversion", "1"]);
        g(&r, &["config", "extensions.partialClone", "origin"]);
        g(&r, &["config", "remote.origin.promisor", "true"]);
        g(&r, &["config", "remote.origin.url", "ssh://nikdo.invalid/x"]);
        g(&r, &["config", "core.sshCommand", &zlo]);
        let chybi = "1234567890123456789012345678901234567890";
        let _ = git(&exe, &r, &["cat-file", "-p", chybi], 20, &env);
        let _ = git_stav(&exe, &r, 20, &env);
        assert!(!znacka.exists());
        let cesta = r.to_string_lossy();
        spust(&exe, &["-C", &cesta, "cat-file", "-p", chybi], Duration::from_secs(20), &env);
        assert!(znacka.exists(), "test nic neověřil: neúplný klon");

        // git-lfs zapsané v repozitáři je v pořádku.
        let r = repo("lfs");
        g(&r, &["config", "filter.lfs.clean", "git-lfs clean -- %f"]);
        g(&r, &["config", "filter.lfs.process", "git-lfs filter-process"]);
        assert!(!nastaveni_bez_programu(&r));
        assert!(git_stav(&exe, &r, 20, &env).is_ok());
        let _ = std::fs::remove_dir_all(&zaklad);
    }

    #[test]
    fn programy_v_nastaveni_repozitare() {
        let v = |z: &[(&str, &str)]| {
            let t: String = z.iter().map(|(r, k)| format!("{r}\0{k}\0")).collect();
            vlastni_program(t.as_bytes())
        };
        assert_eq!(v(&[("system", "filter.lfs.clean\ngit-lfs clean -- %f"), ("global", "filter.x.clean\nx"), ("local", "core.bare\nfalse")]), None);
        assert_eq!(v(&[("local", "filter.lfs.process\ngit-lfs filter-process"), ("local", "filter.lfs.required\ntrue")]), None);
        assert_eq!(v(&[("local", "filter.lfs.clean\ngit-lfs clean -- %f; calc")]).as_deref(), Some("filter.lfs.clean"));
        assert_eq!(v(&[("local", "core.bare\nfalse"), ("worktree", "filter.A.b.process\nx")]).as_deref(), Some("filter.A.b.process"));
        assert_eq!(v(&[("local", "lfs.extension.x.clean\nx")]).as_deref(), Some("lfs.extension.x.clean"));
        // Smudge pouští jen checkout, ten WinSent nedělá.
        assert_eq!(v(&[("local", "filter.x.smudge\nx"), ("local", "filter.x.clean")]), None);
    }

    fn zapis(h: &str, p: &[&str]) -> (String, Vec<String>) {
        (h.to_string(), p.iter().map(|s| s.to_string()).collect())
    }

    #[test]
    fn log_zaznamy() {
        let b = "aaaaaaa1\x1fbbbbbbb2 ccccccc3\x1fHEAD -> main, origin/main, tag: v1.0\x1fIva\x1f1734000000\x1fMerge branch 'x'\x1e\nbbbbbbb2\x1f\x1f\x1fIva\x1f1733990000\x1fPrvní\x1fs oddělovačem\x1e\n";
        let z = parse_log(b.as_bytes());
        assert_eq!(z.len(), 2);
        assert_eq!(z[0].parents, vec!["bbbbbbb2", "ccccccc3"]);
        assert_eq!(z[0].ts, 1_734_000_000);
        assert_eq!(z[0].subject, "Merge branch 'x'");
        assert!(z[1].parents.is_empty());
        assert_eq!(z[1].subject, "První");
        let r = parse_refs(&z[0].refs, &["origin".to_string()]);
        assert_eq!(
            r,
            vec![
                GitRef {
                    name: "HEAD".into(),
                    kind: "head"
                },
                GitRef {
                    name: "main".into(),
                    kind: "local"
                },
                GitRef {
                    name: "origin/main".into(),
                    kind: "remote"
                },
                GitRef {
                    name: "v1.0".into(),
                    kind: "tag"
                },
            ]
        );
        let r = parse_refs(
            "feature/x, origin/HEAD, upstream/dev, refs/stash",
            &["origin".into(), "upstream".into()],
        );
        assert_eq!(
            r.iter()
                .map(|r| (r.name.as_str(), r.kind))
                .collect::<Vec<_>>(),
            vec![("feature/x", "local"), ("upstream/dev", "remote")]
        );
    }

    #[test]
    fn pruhy_linearni_vetveni_a_merge() {
        // M (merge A+B) → A → C, B → C, C → (konec)
        //   M
        //   |\
        //   A B
        //   |/
        //   C
        let c = vec![
            zapis("M", &["A", "B"]),
            zapis("A", &["C"]),
            zapis("B", &["C"]),
            zapis("C", &[]),
        ];
        let (r, sirka) = rozloz_pruhy(&c);
        assert_eq!(sirka, 2);
        let pruhy: Vec<u32> = r.iter().map(|(l, _)| *l).collect();
        assert_eq!(pruhy, vec![0, 0, 1, 0]);
        // M → A rovně, M → B šikmo do pruhu 1.
        assert!(r[0].1.contains(&GrafCara {
            from: 0,
            to: 0,
            color: 0
        }));
        assert!(r[0].1.contains(&GrafCara {
            from: 0,
            to: 1,
            color: 1
        }));
        // Mezi A a B: pruh 0 čeká C, pruh 1 je B.
        assert!(r[1].1.contains(&GrafCara {
            from: 0,
            to: 0,
            color: 0
        }));
        assert!(r[1].1.contains(&GrafCara {
            from: 1,
            to: 1,
            color: 1
        }));
        // B → C: oba pruhy čekají C a sbíhají se do pruhu 0.
        assert!(r[2].1.contains(&GrafCara {
            from: 1,
            to: 0,
            color: 1
        }));
        assert!(r[2].1.contains(&GrafCara {
            from: 0,
            to: 0,
            color: 0
        }));
        // Pod C už nic.
        assert!(r[3].1.is_empty());
    }

    #[test]
    fn pruhy_dva_tipy_a_pokracovani_dolu() {
        // Dvě větve (X, Y) bez společného commitu ve výřezu; Y pokračuje dolů.
        let c = vec![zapis("X", &["X1"]), zapis("Y", &["Y1"]), zapis("X1", &[])];
        let (r, sirka) = rozloz_pruhy(&c);
        assert_eq!(sirka, 2);
        assert_eq!(r.iter().map(|(l, _)| *l).collect::<Vec<_>>(), vec![0, 1, 0]);
        // Y1 není ve výřezu: pruh 1 pokračuje pod poslední řádek.
        assert!(r[2].1.contains(&GrafCara {
            from: 1,
            to: 1,
            color: 1
        }));
        // Uvolněný pruh se použije znovu.
        let c = vec![zapis("A", &[]), zapis("B", &["C"]), zapis("C", &[])];
        let (r, _) = rozloz_pruhy(&c);
        assert_eq!(r.iter().map(|(l, _)| *l).collect::<Vec<_>>(), vec![0, 0, 0]);
    }

    #[test]
    fn pruhy_merge_do_existujiciho_pruhu() {
        // M1 (A, B); B čeká už pruh z dřívějška (tip T → B).
        let c = vec![
            zapis("T", &["B"]),
            zapis("M1", &["A", "B"]),
            zapis("A", &[]),
            zapis("B", &[]),
        ];
        let (r, _) = rozloz_pruhy(&c);
        assert_eq!(r[0].0, 0);
        assert_eq!(r[1].0, 1);
        // Spoj merge → pruh 0 (který čeká B) začíná v uzlu M1 (pruh 1).
        assert!(r[1].1.contains(&GrafCara {
            from: 1,
            to: 0,
            color: 0
        }));
        assert!(r[1].1.contains(&GrafCara {
            from: 0,
            to: 0,
            color: 0
        }));
    }

    #[test]
    fn graf_s_neulozenymi_zmenami() {
        let z = parse_log(b"aaaaaaa1\x1fbbbbbbb2\x1fHEAD -> main\x1fIva\x1f10\x1fdruhy\x1ebbbbbbb2\x1f\x1ftag: v0.1\x1fIva\x1f5\x1fprvni\x1e");
        let (g, sirka) = sestav_graf(&z, &[], Some("aaaaaaa1"), true);
        assert_eq!(g.len(), 3);
        assert_eq!(g[0].kind, "worktree");
        assert_eq!(
            g[0].lines,
            vec![GrafCara {
                from: 0,
                to: 0,
                color: 0
            }]
        );
        assert_eq!(g[1].lane, 0);
        assert_eq!(g[2].kind, "tag");
        assert_eq!(sirka, 1);
        // Čistý strom: bez uzlu změn.
        let (g, _) = sestav_graf(&z, &[], Some("aaaaaaa1"), false);
        assert_eq!(g[0].kind, "commit");
    }

    #[test]
    fn vzdalene_bez_prihlasovacich_udaju() {
        assert_eq!(
            bez_udaju("https://user:ghp_tajne@github.com/a/b.git"),
            "https://github.com/a/b.git"
        );
        assert_eq!(
            bez_udaju("https://ghp_token@github.com/a/b.git"),
            "https://github.com/a/b.git"
        );
        assert_eq!(
            bez_udaju("https://gitlab.com/a/b.git?private_token=x#f"),
            "https://gitlab.com/a/b.git"
        );
        assert_eq!(
            bez_udaju("http://us%40er:p@ss@host:8080/r"),
            "http://host:8080/r"
        );
        assert_eq!(
            bez_udaju("ssh://git@github.com/a/b.git"),
            "ssh://git@github.com/a/b.git"
        );
        assert_eq!(bez_udaju("ssh://git:heslo@host/r.git"), "ssh://host/r.git");
        assert_eq!(
            bez_udaju("git@github.com:a/b.git"),
            "git@github.com:a/b.git"
        );
        assert_eq!(bez_udaju("jmeno:heslo@host:r.git"), "host:r.git");
        assert_eq!(bez_udaju(r"C:\repo@x\b"), r"C:\repo@x\b");
        assert_eq!(
            bez_udaju("https://github.com/a/b"),
            "https://github.com/a/b"
        );
        let r = parse_remotes("origin\thttps://u:t@github.com/a/b.git (fetch)\norigin\thttps://u:t@github.com/a/b.git (push)\nfork\tgit@github.com:x/b.git (fetch)\n");
        assert_eq!(
            r,
            vec![
                GitRemote {
                    name: "origin".into(),
                    url: "https://github.com/a/b.git".into()
                },
                GitRemote {
                    name: "fork".into(),
                    url: "git@github.com:x/b.git".into()
                },
            ]
        );
        assert!(r.iter().all(|r| !r.url.contains(":t@")));
    }

    #[test]
    fn vylouceni_cest() {
        assert!(vyloucena(&norm(Path::new(
            r"C:\Users\x\proj\node_modules\lodash"
        ))));
        assert!(vyloucena(&norm(Path::new(
            r"C:\Users\x\.cargo\registry\src\index\serde-1.0"
        ))));
        assert!(vyloucena(&norm(Path::new(r"C:\Program Files\Git"))));
        assert!(vyloucena(&norm(Path::new(
            r"C:\Users\x\AppData\Local\nvim"
        ))));
        assert!(vyloucena(&norm(Path::new(r"D:\$Recycle.Bin\S-1-5"))));
        assert!(vyloucena(&norm(Path::new(
            r"C:\Users\x\go\pkg\mod\github.com\a"
        ))));
        assert!(vyloucena(&norm(Path::new(
            r"C:\py\Lib\site-packages\numpy"
        ))));
        assert!(vyloucena(&norm(Path::new(r"C:\Windows\System32"))));
        assert!(!vyloucena(&norm(Path::new(
            r"C:\Users\x\Desktop\Projekty\WinSent"
        ))));
        assert!(!vyloucena(&norm(Path::new(r"D:\src\targeting"))));
        assert!(vyloucena(&norm(Path::new(
            r"D:\2022.3.18f1\Editor\Data\Resources\PackageManager"
        ))));
        assert!(vyloucena(&norm(Path::new(
            r"D:\steam\steamapps\workshop\content\250900\1"
        ))));
        assert!(vyloucena(&norm(Path::new(
            r"C:\x\New3D\Library\PackageCache\com.unity.ide"
        ))));
        let profil = norm(Path::new(r"C:\Users\x"));
        assert!(obecna("c:", &profil));
        assert!(obecna(r"c:\users\x", &profil));
        assert!(obecna(r"c:\users\x\desktop", &profil));
        assert!(obecna(r"d:\users", &profil));
        assert!(!obecna(r"c:\users\x\desktop\projekty\winsent", &profil));
        assert!(sedi_znacka("App.csproj", ".csproj", true));
        assert!(!sedi_znacka(".csproj", ".csproj", true));
        assert!(!sedi_znacka("App.csproj.user", ".csproj", true));
        assert!(sedi_znacka("CARGO.TOML", "Cargo.toml", false));
        assert!(!sedi_znacka("bun.lockb", "bun.lock", false));
    }

    #[test]
    fn stav_stromu_souhrn_slozek() {
        let s = StavStromu::z(&[
            ("src/a.rs".into(), 'M'),
            ("src/deep/b.rs".into(), 'U'),
            ("Docs/".into(), '?'),
            ("x.txt".into(), 'A'),
        ]);
        assert_eq!(s.stav("src/a.rs"), Some('M'));
        assert_eq!(s.slozky.get("src"), Some(&'U'));
        assert_eq!(s.slozky.get("src/deep"), Some(&'U'));
        // Velikost písmen: Windows ji nerozlišuje.
        assert_eq!(s.stav("docs"), Some('?'));
        assert_eq!(s.stav("docs/new.md"), Some('?'));
        assert_eq!(s.stav("x.txt"), Some('A'));
        assert_eq!(s.stav("y.txt"), None);
    }

    /// Skutečné hledání projektů a git na tomhle stroji (čte index služby
    /// a spouští jen git status/log/remote). `cargo test -p ui -- --ignored projekty_naostro --nocapture`
    #[test]
    #[ignore]
    fn projekty_naostro() {
        let t = Instant::now();
        let p = projekty(true);
        println!(
            "projekty: {} za {} ms, svazky {:?}",
            p.projects.len(),
            t.elapsed().as_millis(),
            p.volumes
        );
        for n in &p.notes {
            println!("  pozn.: {n}");
        }
        for x in &p.projects {
            let g = x.git.as_ref().map(|g| {
                format!(
                    "{}{}{}",
                    g.branch.clone().unwrap_or_else(|| "(detached)".into()),
                    if g.dirty { " *" } else { "" },
                    g.error
                        .as_ref()
                        .map(|e| format!(" [{e}]"))
                        .unwrap_or_default()
                )
            });
            println!(
                "  {} — {} [{}] {}",
                x.name,
                x.path,
                x.stacks.join(","),
                g.unwrap_or_default()
            );
        }
        for x in p.projects.iter().filter(|x| x.git.is_some()) {
            let t = Instant::now();
            let d = detail(&x.id, true).unwrap();
            let g = d.git.unwrap();
            let druhy = |k: &str| g.graph.iter().filter(|r| r.kind == k).count();
            println!(
                "detail {}: {} ms, {} řádků ({} merge, {} tag, {} worktree), {} pruhů, změny {}/{}/{}/{}, remotes {:?}, poslední {:?}",
                x.name,
                t.elapsed().as_millis(),
                g.graph.len(),
                druhy("merge"),
                druhy("tag"),
                druhy("worktree"),
                g.lanes,
                g.status.staged,
                g.status.modified,
                g.status.untracked,
                g.status.conflicts,
                g.remotes,
                g.last_commit.map(|c| c.subject)
            );
            let s = strom(&x.id, None).unwrap();
            println!("strom: {} položek, skryto {:?}", s.nodes.len(), s.hidden);
        }
    }
}
