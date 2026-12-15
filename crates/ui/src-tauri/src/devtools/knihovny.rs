//! Dev tools → Knihovny: globálně nainstalované balíčky a knihovny po
//! správcích (npm, pip každého Pythonu, cargo install, Scoop, Chocolatey,
//! vcpkg, .NET) a jejich mezipaměti na disku s velikostí.
//!
//! Jen čtení: výpisy (`npm ls -g`, `pip list`, `cargo install --list`,
//! `scoop list`, `choco list`, `vcpkg list`, `dotnet --list-*`) běží bez
//! sítě; „novější existuje“ (`npm outdated`, `pip list --outdated`,
//! `scoop status`, `choco outdated`) jde na síť, a proto jen na kliknutí
//! u jednoho správce. Spustitelné soubory bere z detekce nástrojů, UI
//! posílá jen id správce z vlastní odpovědi. Velikost mezipamětí se
//! počítá zvlášť (projití stovek tisíc souborů trvá sekundy) a drží se
//! v cache, dokud se nevynutí znovu.

use super::*;

// ─────────────────────────────── DTO ───────────────────────────────

/// Odpověď `query_dev_libraries`.
#[derive(Debug, Clone, Serialize)]
pub struct KnihovnyDto {
    pub managers: Vec<Spravce>,
    pub scanned_ts: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Spravce {
    /// Stabilní: "npm", "pip:<klíč instalace>", "cargo", "scoop"…
    pub id: String,
    /// npm | pip | cargo | scoop | choco | vcpkg | dotnet | nuget | maven | gradle | go
    pub kind: &'static str,
    /// Nástroj z detekce (ikona v UI).
    pub tool_id: &'static str,
    pub name: String,
    pub detail: Option<String>,
    pub path: Option<String>,
    pub packages: Vec<Balicek>,
    /// Umí správce levně říct „novější existuje“ (na kliknutí, síť)?
    pub can_check: bool,
    pub checked_ts: Option<i64>,
    pub check_error: Option<String>,
    /// Výpis selhal (správce je, ale nic nevrátil).
    pub error: Option<String>,
    pub caches: Vec<Mezipamet>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Balicek {
    pub name: String,
    pub version: Option<String>,
    pub latest: Option<String>,
    pub outdated: bool,
    /// Odkud (git, místní cesta), triplet vcpkg, binárky cargo…
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Mezipamet {
    pub id: String,
    pub label: String,
    pub path: String,
}

/// Odpověď `query_dev_cache_sizes` (po jedné mezipaměti).
#[derive(Debug, Clone, Serialize)]
pub struct VelikostMezipameti {
    pub id: String,
    pub bytes: u64,
    pub files: u64,
    /// Počítání přerušil strop (čas, počet souborů) — skutečnost je víc.
    pub truncated: bool,
}

fn balicek(name: &str, version: Option<&str>, note: Option<String>) -> Balicek {
    Balicek {
        name: name.to_string(),
        version: version.map(str::to_string).filter(|v| !v.is_empty()),
        latest: None,
        outdated: false,
        note,
    }
}

// ─────────────────────────────── parsery ───────────────────────────────

/// `npm ls -g --depth=0 --json`: `{"dependencies": {"npm": {"version": "10.9.2"}}}`.
fn parse_npm_ls(text: &str) -> Option<Vec<Balicek>> {
    let v: serde_json::Value = serde_json::from_str(text.trim()).ok()?;
    let mut out: Vec<Balicek> = v
        .get("dependencies")
        .and_then(|d| d.as_object())
        .map(|d| {
            d.iter()
                .map(|(n, i)| {
                    let note = i
                        .get("resolved")
                        .and_then(|r| r.as_str())
                        .filter(|r| r.starts_with("file:") || r.starts_with("git"))
                        .map(|r| format!("odkaz: {}", r.trim_start_matches("file:")));
                    balicek(n, i.get("version").and_then(|x| x.as_str()), note)
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by_key(|b| b.name.to_lowercase());
    Some(out)
}

/// `npm outdated -g --json`: `{"npm": {"current": "10.8.1", "latest": "10.9.2"}}`.
/// Kód 1 = něco je zastaralé; výstup platí i tak.
fn parse_npm_outdated(text: &str) -> Option<HashMap<String, String>> {
    let t = text.trim();
    if t.is_empty() {
        return Some(HashMap::new());
    }
    let v: serde_json::Value = serde_json::from_str(t).ok()?;
    Some(
        v.as_object()?
            .iter()
            .filter_map(|(n, i)| Some((n.clone(), i.get("latest")?.as_str()?.to_string())))
            .collect(),
    )
}

/// PEP 503: názvy balíčků pipu nerozlišují velikost ani `-`/`_`/`.`.
fn pip_jmeno(n: &str) -> String {
    n.to_lowercase().replace(['_', '.'], "-")
}

/// `pip list --format=json`: `[{"name": "pip", "version": "24.3.1"}]`.
fn parse_pip_list(text: &str) -> Option<Vec<Balicek>> {
    let v: serde_json::Value = serde_json::from_str(text.trim()).ok()?;
    let mut out: Vec<Balicek> = v
        .as_array()?
        .iter()
        .filter_map(|i| {
            let n = i.get("name")?.as_str()?;
            let note = i
                .get("editable_project_location")
                .and_then(|x| x.as_str())
                .map(|x| format!("vývojová instalace: {x}"));
            Some(balicek(n, i.get("version").and_then(|x| x.as_str()), note))
        })
        .collect();
    out.sort_by_key(|b| b.name.to_lowercase());
    Some(out)
}

/// `pip list --outdated --format=json`: `[{"name", "version", "latest_version"}]`.
pub(super) fn parse_pip_outdated(text: &str) -> Option<HashMap<String, String>> {
    let v: serde_json::Value = serde_json::from_str(text.trim()).ok()?;
    Some(
        v.as_array()?
            .iter()
            .filter_map(|i| {
                Some((
                    pip_jmeno(i.get("name")?.as_str()?),
                    i.get("latest_version")?.as_str()?.to_string(),
                ))
            })
            .collect(),
    )
}

/// Jména pro `pip install --upgrade` z `pip list --outdated`: bez
/// vývojových instalací (`editable_project_location`) — upgrade podle
/// holého jména by místní balíček nahradil cizím stejnojmenným z PyPI.
pub(super) fn parse_pip_k_aktualizaci(text: &str) -> Option<Vec<String>> {
    let v: serde_json::Value = serde_json::from_str(text.trim()).ok()?;
    let mut out: Vec<String> = v
        .as_array()?
        .iter()
        .filter(|i| i.get("editable_project_location").is_none() && i.get("latest_version").is_some())
        .filter_map(|i| Some(pip_jmeno(i.get("name")?.as_str()?)))
        .collect();
    out.sort();
    out.dedup();
    Some(out)
}

/// `cargo install --list`:
/// ```text
/// ripgrep v14.1.0:
///     rg.exe
/// tauri-cli v2.0.0 (https://github.com/tauri-apps/tauri#abc):
///     cargo-tauri.exe
/// ```
pub(super) fn parse_cargo_list(text: &str) -> Vec<Balicek> {
    let mut out: Vec<Balicek> = Vec::new();
    let mut binarky: Vec<Vec<String>> = Vec::new();
    for r in text.lines() {
        if r.trim().is_empty() {
            continue;
        }
        if r.starts_with(char::is_whitespace) {
            if let Some(b) = binarky.last_mut() {
                b.push(r.trim().to_string());
            }
            continue;
        }
        let Some(h) = r.trim_end().strip_suffix(':') else {
            continue;
        };
        let (hlava, zdroj) = match h.split_once(" (") {
            Some((a, b)) => (a, b.strip_suffix(')').map(str::to_string)),
            None => (h, None),
        };
        let mut c = hlava.split_whitespace();
        let Some(n) = c.next() else { continue };
        let v = c.next().map(|v| v.trim_start_matches('v'));
        out.push(balicek(n, v, zdroj));
        binarky.push(Vec::new());
    }
    for (b, bins) in out.iter_mut().zip(binarky) {
        if !bins.is_empty() {
            let s = format!("spouští: {}", bins.join(", "));
            b.note = Some(match b.note.take() {
                Some(z) => format!("{z} · {s}"),
                None => s,
            });
        }
    }
    out
}

/// Tabulka PowerShellu (Format-Table): sloupce začínají tam, kde skupiny
/// pomlček pod hlavičkou. Řádky do první prázdné řádky po tabulce.
fn tabulka(text: &str) -> Vec<Vec<String>> {
    let radky: Vec<&str> = text.lines().collect();
    let Some(ip) = radky.iter().position(|r| {
        let t = r.trim();
        t.starts_with("--") && t.chars().all(|c| c == '-' || c == ' ')
    }) else {
        return Vec::new();
    };
    let pom: Vec<char> = radky[ip].chars().collect();
    let sloupce: Vec<usize> = (0..pom.len())
        .filter(|&i| pom[i] == '-' && (i == 0 || pom[i - 1] == ' '))
        .collect();
    let mut out = Vec::new();
    for r in &radky[ip + 1..] {
        if r.trim().is_empty() {
            if out.is_empty() {
                continue;
            }
            break;
        }
        let c: Vec<char> = r.chars().collect();
        let bunky = (0..sloupce.len())
            .map(|k| {
                let a = sloupce[k];
                let b = sloupce.get(k + 1).copied().unwrap_or(c.len()).min(c.len());
                if a >= c.len() || a >= b {
                    String::new()
                } else {
                    c[a..b].iter().collect::<String>().trim().to_string()
                }
            })
            .collect();
        out.push(bunky);
    }
    out
}

/// `scoop list`: tabulka Name/Version/Source/Updated/Info; starý scoop
/// tiskne „  git 2.26.2.windows.1 [main]“.
fn parse_scoop_list(text: &str) -> Vec<Balicek> {
    let t = tabulka(text);
    if !t.is_empty() {
        return t
            .into_iter()
            .filter(|r| r.first().is_some_and(|n| !n.is_empty()))
            .map(|r| {
                let mut pozn: Vec<String> = Vec::new();
                if let Some(s) = r.get(2).filter(|s| !s.is_empty()) {
                    pozn.push(format!("bucket {s}"));
                }
                if let Some(i) = r.get(4).filter(|s| !s.is_empty()) {
                    pozn.push(i.clone());
                }
                balicek(
                    &r[0],
                    r.get(1).map(String::as_str),
                    (!pozn.is_empty()).then(|| pozn.join(" · ")),
                )
            })
            .collect();
    }
    let mut out = Vec::new();
    let mut v_seznamu = false;
    for r in text.lines() {
        if r.to_lowercase().contains("installed apps") {
            v_seznamu = true;
            continue;
        }
        if !v_seznamu || !r.starts_with("  ") {
            continue;
        }
        let mut c = r.split_whitespace();
        if let (Some(n), Some(v)) = (c.next(), c.next()) {
            let b = c
                .next()
                .map(|b| format!("bucket {}", b.trim_matches(['[', ']'])));
            out.push(balicek(n, Some(v), b));
        }
    }
    out
}

/// `choco list -r` (v2, jen místní) / `choco list --local-only -r` (v1):
/// „git|2.47.1“.
fn parse_choco_list(text: &str) -> Vec<Balicek> {
    text.lines()
        .filter_map(|r| {
            let (n, v) = r.trim().split_once('|')?;
            let v = v.split('|').next().unwrap_or(v);
            (!n.is_empty() && v.starts_with(|c: char| c.is_ascii_digit()))
                .then(|| balicek(n, Some(v), None))
        })
        .collect()
}

/// `vcpkg list`: „zlib:x64-windows    1.3.1#1    A compression library“.
fn parse_vcpkg_list(text: &str) -> Vec<Balicek> {
    text.lines()
        .filter_map(|r| {
            let mut c = r.split_whitespace();
            let jm = c.next()?;
            let (n, triplet) = jm.split_once(':')?;
            let v = c.next()?;
            if !v.starts_with(|ch: char| ch.is_ascii_digit()) && !v.contains('-') {
                return None;
            }
            Some(balicek(n, Some(v), Some(triplet.to_string())))
        })
        .collect()
}

/// Stáří choco: v1 `choco list` hledá na INTERNETU (celý komunitní
/// repozitář), místní seznam je až s `--local-only`. Od v2 je `list`
/// jen místní a `--local-only` neexistuje.
fn choco_list_args(verze: Option<&str>) -> &'static [&'static str] {
    match verze.and_then(hlavni) {
        Some(m) if m < 2 => &["list", "--local-only", "-r"],
        _ => &["list", "-r"],
    }
}

// ─────────────────────────────── mezipaměti ───────────────────────────────

fn mezipameti(kind: &str, env: &Prostredi) -> Vec<Mezipamet> {
    let p = |id: &str, label: &str, cesta: PathBuf| (id.to_string(), label.to_string(), cesta);
    let prom = |n: &str| env.prom(n).map(PathBuf::from);
    let kandidati: Vec<(String, String, PathBuf)> = match kind {
        "npm" => vec![
            p(
                "npm-cache",
                "Mezipaměť npm",
                env.localappdata.join("npm-cache"),
            ),
            p(
                "yarn-cache",
                "Mezipaměť Yarn",
                env.localappdata.join(r"Yarn\Cache"),
            ),
            p(
                "pnpm-store",
                "Úložiště pnpm",
                env.localappdata.join(r"pnpm\store"),
            ),
        ],
        "pip" => vec![p(
            "pip-cache",
            "Mezipaměť pip",
            prom("PIP_CACHE_DIR").unwrap_or_else(|| env.localappdata.join(r"pip\Cache")),
        )],
        "cargo" => vec![
            p(
                "cargo-registry",
                "Registr crates (~/.cargo/registry)",
                env.cargo_home().join("registry"),
            ),
            p(
                "cargo-git",
                "Git závislosti (~/.cargo/git)",
                env.cargo_home().join("git"),
            ),
        ],
        "scoop" => env
            .scoop_koreny()
            .into_iter()
            .enumerate()
            .map(|(i, k)| {
                p(
                    &format!("scoop-cache-{i}"),
                    "Stažené instalátory Scoopu",
                    k.join("cache"),
                )
            })
            .collect(),
        "maven" => vec![p(
            "m2",
            "Místní repozitář (~/.m2/repository)",
            env.profil.join(r".m2\repository"),
        )],
        "gradle" => vec![p(
            "gradle",
            "Cache Gradlu (~/.gradle/caches)",
            prom("GRADLE_USER_HOME")
                .unwrap_or_else(|| env.profil.join(".gradle"))
                .join("caches"),
        )],
        "nuget" => vec![
            p(
                "nuget-packages",
                "Globální složka balíčků (~/.nuget/packages)",
                prom("NUGET_PACKAGES").unwrap_or_else(|| env.profil.join(r".nuget\packages")),
            ),
            p(
                "nuget-http",
                "HTTP mezipaměť NuGetu",
                env.localappdata.join(r"NuGet\v3-cache"),
            ),
        ],
        "go" => vec![p(
            "go-mod",
            "Cache modulů Go",
            prom("GOMODCACHE").unwrap_or_else(|| {
                prom("GOPATH")
                    .unwrap_or_else(|| env.profil.join("go"))
                    .join(r"pkg\mod")
            }),
        )],
        _ => Vec::new(),
    };
    kandidati
        .into_iter()
        .filter(|(_, _, c)| c.is_dir())
        .map(|(id, label, c)| Mezipamet {
            id,
            label,
            path: zobraz_cestu(&c),
        })
        .collect()
}

/// Velikost složky bez následování odkazů (junction ve scoopu by jinak
/// počítal `current` dvakrát a symlink mohl vést kamkoli). Strop času
/// a počtu souborů — přesné číslo u obří cache nestojí za minuty disku.
pub(super) fn velikost_slozky(koren: &Path, limit: Duration, max_souboru: u64) -> (u64, u64, bool) {
    let start = Instant::now();
    let (mut bajty, mut soubory) = (0u64, 0u64);
    let mut fronta = vec![koren.to_path_buf()];
    while let Some(d) = fronta.pop() {
        if start.elapsed() > limit || soubory >= max_souboru {
            return (bajty, soubory, true);
        }
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                fronta.push(e.path());
            } else {
                // Na Windows nese metadata položky už výpis složky
                // (FindNextFile) — žádné další otevírání souboru.
                bajty += e.metadata().map(|m| m.len()).unwrap_or(0);
                soubory += 1;
            }
        }
    }
    (bajty, soubory, false)
}

/// Balíčky v globální složce NuGetu: `<id>\<verze>\` (jen výpis dvou úrovní).
fn nuget_balicky(slozka: &Path) -> Vec<Balicek> {
    let mut out: Vec<Balicek> = std::fs::read_dir(slozka)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| {
            let mut verze: Vec<String> = std::fs::read_dir(e.path())
                .into_iter()
                .flatten()
                .flatten()
                .map(|v| v.file_name().to_string_lossy().to_string())
                .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()))
                .collect();
            verze.sort_by(|a, b| porovnej(b, a));
            let note =
                (verze.len() > 1).then(|| format!("{} verzí: {}", verze.len(), verze.join(", ")));
            balicek(
                &e.file_name().to_string_lossy(),
                verze.first().map(String::as_str),
                note,
            )
        })
        .collect();
    out.sort_by_key(|b| b.name.to_lowercase());
    out
}

// ─────────────────────────────── výpis ───────────────────────────────

/// Co hostitel ví o správci a UI ne: čím se ptá.
#[derive(Clone)]
struct Spusteni {
    kind: &'static str,
    exe: PathBuf,
    /// Rozbité npm se obchází: `exe` je node.exe a tohle npm-cli.js
    /// přibalené k Node.js.
    cli: Option<PathBuf>,
}

fn vcpkg_exe(env: &Prostredi) -> Option<PathBuf> {
    let mut k: Vec<PathBuf> = Vec::new();
    if let Some(r) = env.prom("VCPKG_ROOT") {
        k.push(PathBuf::from(r).join("vcpkg.exe"));
    }
    k.extend(env.najdi("vcpkg").into_iter().map(|(p, _)| p));
    for d in [
        r"C:\vcpkg",
        r"C:\src\vcpkg",
        r"C:\dev\vcpkg",
        r"C:\tools\vcpkg",
    ] {
        k.push(PathBuf::from(d).join("vcpkg.exe"));
    }
    k.push(env.profil.join(r"vcpkg\vcpkg.exe"));
    // vcpkg přibalený k Visual Studiu umí jen režim manifestu; `list`
    // tam skončí chybou a nic by neřekl.
    k.into_iter()
        .filter(|p| !norm(p).contains(r"\microsoft visual studio\"))
        .find(|p| p.is_file())
}

fn spravce(
    id: String,
    kind: &'static str,
    tool_id: &'static str,
    name: String,
    detail: Option<String>,
    path: Option<String>,
    can_check: bool,
) -> Spravce {
    Spravce {
        id,
        kind,
        tool_id,
        name,
        detail,
        path,
        packages: Vec::new(),
        can_check,
        checked_ts: None,
        check_error: None,
        error: None,
        caches: Vec::new(),
    }
}

fn chyba_vypisu(co: &str, v: &Option<Vystup>) -> String {
    match v {
        None => format!("{co} nedoběhl včas"),
        Some(v) => {
            let r = v
                .err
                .lines()
                .chain(v.out.lines())
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("bez výstupu");
            format!("{co}: {r}")
        }
    }
}

/// Jedna úloha výpisu (souběžně s ostatními).
enum Uloha {
    /// (co ukázat, čím se zeptat)
    Npm(PathBuf, npm::Volani),
    Pip(String, PathBuf, Option<String>),
    Cargo(PathBuf),
    Scoop(PathBuf),
    Choco(PathBuf, Option<String>),
    Vcpkg(PathBuf),
    Dotnet(PathBuf),
}

fn proved(u: Uloha, env: &Prostredi) -> (Spravce, Option<Spusteni>) {
    let lim = Duration::from_secs;
    match u {
        Uloha::Npm(exe, volani) => {
            let mut s = spravce(
                "npm".into(),
                "npm",
                "npm",
                "npm — globální balíčky".into(),
                None,
                Some(zobraz_cestu(&exe)),
                true,
            );
            let v = volani.spust(&["ls", "-g", "--depth=0", "--json"], lim(30), env);
            match v.as_ref().and_then(|v| parse_npm_ls(&v.out)) {
                Some(b) => s.packages = b,
                None => s.error = Some(chyba_vypisu("npm ls", &v)),
            }
            let sp = Spusteni {
                kind: "npm",
                exe: volani.node,
                cli: volani.cli,
            };
            (s, Some(sp))
        }
        Uloha::Pip(klic, py, verze) => {
            let name = match &verze {
                Some(v) => format!("pip — Python {v}"),
                None => "pip — Python".into(),
            };
            let mut s = spravce(
                format!("pip:{klic}"),
                "pip",
                "python",
                name,
                None,
                Some(zobraz_cestu(&py)),
                true,
            );
            let v = spust(
                &py,
                &[
                    "-m",
                    "pip",
                    "list",
                    "--format=json",
                    "--disable-pip-version-check",
                    "--no-input",
                ],
                lim(30),
                env,
            );
            match v.as_ref().and_then(|v| parse_pip_list(&v.out)) {
                Some(b) => s.packages = b,
                None => s.error = Some(chyba_vypisu("pip list", &v)),
            }
            (
                s,
                Some(Spusteni {
                    kind: "pip",
                    exe: py,
                    cli: None,
                }),
            )
        }
        Uloha::Cargo(exe) => {
            let mut s = spravce(
                "cargo".into(),
                "cargo",
                "cargo",
                "Cargo — nainstalované programy".into(),
                Some("cargo install".into()),
                Some(zobraz_cestu(&exe)),
                false,
            );
            let v = spust(&exe, &["install", "--list"], lim(20), env);
            match &v {
                Some(o) if o.kod == Some(0) => s.packages = parse_cargo_list(&o.out),
                _ => s.error = Some(chyba_vypisu("cargo install --list", &v)),
            }
            (s, None)
        }
        Uloha::Scoop(exe) => {
            let mut s = spravce(
                "scoop".into(),
                "scoop",
                "scoop",
                "Scoop".into(),
                None,
                Some(zobraz_cestu(&exe)),
                true,
            );
            let v = spust(&exe, &["list"], lim(40), env);
            match &v {
                Some(o) if o.kod == Some(0) => s.packages = parse_scoop_list(&o.vse()),
                _ => s.error = Some(chyba_vypisu("scoop list", &v)),
            }
            let sp = Spusteni {
                kind: "scoop",
                exe,
                cli: None,
            };
            (s, Some(sp))
        }
        Uloha::Choco(exe, verze) => {
            let mut s = spravce(
                "choco".into(),
                "choco",
                "choco",
                "Chocolatey".into(),
                None,
                Some(zobraz_cestu(&exe)),
                true,
            );
            let v = spust(&exe, choco_list_args(verze.as_deref()), lim(60), env);
            match &v {
                Some(o) if o.kod == Some(0) => s.packages = parse_choco_list(&o.out),
                _ => s.error = Some(chyba_vypisu("choco list", &v)),
            }
            let sp = Spusteni {
                kind: "choco",
                exe,
                cli: None,
            };
            (s, Some(sp))
        }
        Uloha::Vcpkg(exe) => {
            let mut s = spravce(
                "vcpkg".into(),
                "vcpkg",
                "vcpkg",
                "vcpkg — knihovny C/C++".into(),
                None,
                Some(zobraz_cestu(&exe)),
                false,
            );
            let v = spust_syrove(
                &exe,
                &["list"],
                lim(30),
                env,
                &[("VCPKG_DISABLE_METRICS", "1")],
            );
            match &v {
                Some(o) if o.kod == Some(0) => {
                    s.packages = parse_vcpkg_list(&String::from_utf8_lossy(&o.out))
                }
                _ => {
                    let v = v.map(|o| Vystup {
                        out: String::from_utf8_lossy(&o.out).into_owned(),
                        err: String::from_utf8_lossy(&o.err).into_owned(),
                        kod: o.kod,
                    });
                    s.error = Some(chyba_vypisu("vcpkg list", &v));
                }
            }
            (s, None)
        }
        Uloha::Dotnet(exe) => {
            let mut s = spravce(
                "dotnet".into(),
                "dotnet",
                "dotnet",
                ".NET — SDK a běhová prostředí".into(),
                None,
                Some(zobraz_cestu(&exe)),
                false,
            );
            let sdk = spust(&exe, &["--list-sdks"], lim(10), env);
            let rt = spust(&exe, &["--list-runtimes"], lim(10), env);
            for (jm, verze, dir) in sdk
                .as_ref()
                .map(|v| cti_dotnet_seznam(&v.out))
                .unwrap_or_default()
            {
                let n = if jm.is_empty() { "SDK".to_string() } else { jm };
                s.packages
                    .push(balicek(&n, Some(&verze), Some(zobraz_cestu(&dir))));
            }
            for (jm, verze, dir) in rt
                .as_ref()
                .map(|v| cti_dotnet_seznam(&v.out))
                .unwrap_or_default()
            {
                s.packages
                    .push(balicek(&jm, Some(&verze), Some(zobraz_cestu(&dir))));
            }
            if s.packages.is_empty() {
                s.error = Some(chyba_vypisu("dotnet --list-runtimes", &rt));
            }
            (s, None)
        }
    }
}

fn vypis() -> (KnihovnyDto, HashMap<String, Spusteni>) {
    let d = detekce(false);
    let tools = &d.tools;
    let env = Prostredi::nacti();
    let mut ulohy = Vec::new();
    if let Some(i) = npm::hlavni_npm(tools) {
        // Rozbité npm by vrátilo jen výpis chyby; přibalené k Node.js
        // čte tutéž složku globálních balíčků.
        let volani = if i.problem.is_some() {
            npm::volani(tools, i)
        } else {
            i.exe.clone().map(|node| npm::Volani { node, cli: None })
        };
        if let (Some(e), Some(v)) = (i.exe.clone(), volani) {
            ulohy.push(Uloha::Npm(e, v));
        }
    }
    // pip každého Pythonu zvlášť: balíčky patří instalaci Pythonu,
    // ne „pipu“ obecně. Aktivní (z terminálu) první.
    let mut pipy: Vec<&DevInstall> = tools
        .iter()
        .filter(|t| t.id == "pip")
        .flat_map(|t| &t.installs)
        .collect();
    pipy.sort_by_key(|i| !i.active);
    for i in pipy {
        if let Some(py) = &i.exe {
            ulohy.push(Uloha::Pip(
                i.key.clone(),
                py.clone(),
                verze_rodice(tools, "python", i),
            ));
        }
    }
    if let Some(e) = exe_nastroje(tools, "cargo") {
        ulohy.push(Uloha::Cargo(e));
    }
    if let Some(e) = exe_nastroje(tools, "scoop") {
        ulohy.push(Uloha::Scoop(e));
    }
    if let Some(e) = exe_nastroje(tools, "choco") {
        let v = tools
            .iter()
            .find(|t| t.id == "choco")
            .and_then(|t| t.installs.iter().find(|i| i.active).or(t.installs.first()))
            .and_then(|i| i.version.clone());
        ulohy.push(Uloha::Choco(e, v));
    }
    if let Some(e) = vcpkg_exe(&env) {
        ulohy.push(Uloha::Vcpkg(e));
    }
    if let Some(e) = exe_nastroje(tools, "dotnet") {
        ulohy.push(Uloha::Dotnet(e));
    }
    let hotove = paralelne(ulohy, VLAKEN, |u| proved(u, &env));
    let mut managers = Vec::new();
    let mut spusteni = HashMap::new();
    let mut pip_cache = false;
    for (mut s, sp) in hotove {
        // Mezipaměť pipu je jedna pro všechny Pythony — u prvního.
        let kind = if s.kind == "pip" && pip_cache {
            ""
        } else {
            s.kind
        };
        if s.kind == "pip" {
            pip_cache = true;
        }
        s.caches = mezipameti(kind, &env);
        if let Some(sp) = sp {
            spusteni.insert(s.id.clone(), sp);
        }
        managers.push(s);
    }
    // Jen mezipaměti/úložiště (bez správce v PATH, třeba Maven přes IDE).
    for (kind, tool, name) in [
        ("nuget", "dotnet", "NuGet — globální složka balíčků"),
        ("maven", "java", "Maven — místní repozitář"),
        ("gradle", "java", "Gradle — cache"),
        ("go", "go", "Go — cache modulů"),
    ] {
        let caches = mezipameti(kind, &env);
        if caches.is_empty() {
            continue;
        }
        let mut s = spravce(kind.into(), kind, tool, name.into(), None, None, false);
        if kind == "nuget" {
            if let Some(c) = caches.iter().find(|c| c.id == "nuget-packages") {
                s.packages = nuget_balicky(Path::new(&c.path));
            }
        }
        s.caches = caches;
        managers.push(s);
    }
    (
        KnihovnyDto {
            managers,
            scanned_ts: ted(),
        },
        spusteni,
    )
}

/// „Novější existuje“ pro jednoho správce (síť).
fn zkontroluj_spravce(s: &mut Spravce, sp: &Spusteni, env: &Prostredi) {
    let lim = Duration::from_secs;
    let nove: Result<HashMap<String, String>, String> = match sp.kind {
        "npm" => {
            let v = npm::Volani {
                node: sp.exe.clone(),
                cli: sp.cli.clone(),
            }
            .spust(&["outdated", "-g", "--json"], lim(90), env);
            v.as_ref()
                .and_then(|o| parse_npm_outdated(&o.out))
                .ok_or_else(|| chyba_vypisu("npm outdated", &v))
        }
        "pip" => {
            let v = spust(
                &sp.exe,
                &[
                    "-m",
                    "pip",
                    "list",
                    "--outdated",
                    "--format=json",
                    "--disable-pip-version-check",
                    "--no-input",
                ],
                lim(120),
                env,
            );
            v.as_ref()
                .and_then(|o| parse_pip_outdated(&o.out))
                .ok_or_else(|| chyba_vypisu("pip list --outdated", &v))
        }
        "scoop" => {
            let v = spust(&sp.exe, &["status"], lim(90), env);
            match &v {
                Some(o) if o.kod == Some(0) => Ok(parse_scoop_status(&o.vse())
                    .aplikace
                    .into_iter()
                    .map(|(k, (_, n))| (k, n))
                    .collect()),
                _ => Err(chyba_vypisu("scoop status", &v)),
            }
        }
        "choco" => {
            let v = spust(&sp.exe, &["outdated", "-r"], lim(120), env);
            match &v {
                Some(o) if o.kod.is_some_and(|k| k == 0 || k == 2) => {
                    Ok(parse_choco_outdated(&o.out)
                        .into_iter()
                        .map(|(k, (_, n))| (k, n))
                        .collect())
                }
                _ => Err(chyba_vypisu("choco outdated", &v)),
            }
        }
        _ => Err("Tenhle správce novější verze levně nezjistí".into()),
    };
    match nove {
        Ok(m) => {
            for b in s.packages.iter_mut() {
                let k = match sp.kind {
                    "pip" => pip_jmeno(&b.name),
                    "npm" => b.name.clone(),
                    _ => b.name.to_lowercase(),
                };
                b.latest = m.get(&k).cloned();
                // Správce vrací jen to, co sám považuje za zastaralé; verze
                // mimo semver (scoop „nightly“) proto stačí, když nejsou
                // stejné a nainstalovaná není novější.
                b.outdated = match (&b.version, &b.latest) {
                    (Some(v), Some(l)) => v != l && porovnej(v, l) != std::cmp::Ordering::Greater,
                    (None, Some(_)) => true,
                    _ => false,
                };
            }
            s.check_error = None;
        }
        Err(e) => s.check_error = Some(e),
    }
    s.checked_ts = Some(ted());
}

// ─────────────────────────────── cache ───────────────────────────────

#[derive(Default)]
struct Stav {
    dto: Option<KnihovnyDto>,
    spusteni: HashMap<String, Spusteni>,
    velikosti: Option<Vec<VelikostMezipameti>>,
}

static STAV_K: Mutex<Option<Stav>> = Mutex::new(None);
static VYPIS_BEZI: Mutex<()> = Mutex::new(());
static VELIKOSTI_BEZI: Mutex<()> = Mutex::new(());

fn s_stav<R>(f: impl FnOnce(&mut Stav) -> R) -> R {
    let mut g = STAV_K.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(Stav::default))
}

fn knihovny(force: bool) -> KnihovnyDto {
    let _g = VYPIS_BEZI.lock().unwrap_or_else(|e| e.into_inner());
    if !force {
        if let Some(d) = s_stav(|s| s.dto.clone()) {
            return d;
        }
    }
    let (d, sp) = vypis();
    s_stav(|s| {
        s.dto = Some(d.clone());
        s.spusteni = sp;
    });
    d
}

fn kontrola_spravce(id: &str) -> Result<Spravce, String> {
    let (mut s, sp) = s_stav(|st| {
        let s = st
            .dto
            .as_ref()?
            .managers
            .iter()
            .find(|m| m.id == id)?
            .clone();
        let sp = st.spusteni.get(id)?.clone();
        Some((s, sp))
    })
    .ok_or("Neznámý správce, nebo novější verze nezjistí — obnov seznam")?;
    let env = Prostredi::nacti();
    zkontroluj_spravce(&mut s, &sp, &env);
    s_stav(|st| {
        if let Some(m) = st
            .dto
            .as_mut()
            .and_then(|d| d.managers.iter_mut().find(|m| m.id == id))
        {
            *m = s.clone();
        }
    });
    Ok(s)
}

fn velikosti(force: bool) -> Vec<VelikostMezipameti> {
    let _g = VELIKOSTI_BEZI.lock().unwrap_or_else(|e| e.into_inner());
    if !force {
        if let Some(v) = s_stav(|s| s.velikosti.clone()) {
            return v;
        }
    }
    let d = s_stav(|s| s.dto.clone()).unwrap_or_else(|| knihovny(false));
    let mut videne = HashSet::new();
    let caches: Vec<Mezipamet> = d
        .managers
        .iter()
        .flat_map(|m| m.caches.iter().cloned())
        .filter(|c| videne.insert(c.id.clone()))
        .collect();
    // Čtyři naráz: disk to unese, a každá cache je jiný strom složek.
    let v = paralelne(caches, 4, |c| {
        let (bytes, files, truncated) =
            velikost_slozky(Path::new(&c.path), Duration::from_secs(60), 3_000_000);
        VelikostMezipameti {
            id: c.id,
            bytes,
            files,
            truncated,
        }
    });
    s_stav(|s| s.velikosti = Some(v.clone()));
    v
}

// ─────────────────────────── Tauri příkazy ───────────────────────────

/// Globální balíčky po správcích (bez sítě). Z cache, dokud `force`.
#[tauri::command]
pub async fn query_dev_libraries(force: Option<bool>) -> Result<KnihovnyDto, String> {
    let force = force.unwrap_or(false);
    crate::v_poolu(move || knihovny(force)).await
}

/// Novější verze balíčků jednoho správce (síť; jen na kliknutí).
#[tauri::command]
pub async fn check_dev_library_updates(id: String) -> Result<Spravce, String> {
    crate::v_poolu(move || kontrola_spravce(&id)).await?
}

/// Velikosti mezipamětí správců (projití složek; z cache, dokud `force`).
#[tauri::command]
pub async fn query_dev_cache_sizes(force: Option<bool>) -> Result<Vec<VelikostMezipameti>, String> {
    let force = force.unwrap_or(false);
    crate::v_poolu(move || velikosti(force)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn npm_ls_a_outdated() {
        let ls = r#"{"version":"","name":"lib","dependencies":{"pnpm":{"version":"9.15.0","overridden":false},"npm":{"version":"10.9.2","overridden":false},"moje":{"version":"1.0.0","resolved":"file:../../src/moje","overridden":false}}}"#;
        let b = parse_npm_ls(ls).unwrap();
        assert_eq!(
            b.iter()
                .map(|x| (x.name.as_str(), x.version.as_deref()))
                .collect::<Vec<_>>(),
            vec![
                ("moje", Some("1.0.0")),
                ("npm", Some("10.9.2")),
                ("pnpm", Some("9.15.0"))
            ]
        );
        assert_eq!(b[0].note.as_deref(), Some("odkaz: ../../src/moje"));
        assert_eq!(parse_npm_ls("{}").unwrap(), vec![]);
        assert!(parse_npm_ls("npm ERR! nějaká chyba").is_none());
        let o = parse_npm_outdated(r#"{"npm":{"current":"10.8.1","wanted":"10.9.2","latest":"10.9.2","dependent":"global","location":"C:\\x"}}"#).unwrap();
        assert_eq!(o.get("npm").map(String::as_str), Some("10.9.2"));
        assert!(parse_npm_outdated("").unwrap().is_empty());
    }

    #[test]
    fn pip_list_a_outdated() {
        let l = r#"[{"name": "pip", "version": "24.3.1"}, {"name": "Django", "version": "5.1"}, {"name": "muj-balik", "version": "0.1", "editable_project_location": "C:\\src\\muj"}]"#;
        let b = parse_pip_list(l).unwrap();
        assert_eq!(b.len(), 3);
        assert_eq!(b[0].name, "Django");
        assert_eq!(
            b[1].note.as_deref(),
            Some(r"vývojová instalace: C:\src\muj")
        );
        let o = parse_pip_outdated(r#"[{"name": "Django", "version": "5.1", "latest_version": "5.1.4", "latest_filetype": "wheel"}, {"name": "typing_extensions", "version": "4.0", "latest_version": "4.12.2", "latest_filetype": "wheel"}]"#).unwrap();
        assert_eq!(o.get("django").map(String::as_str), Some("5.1.4"));
        // Vývojová instalace (pip install -e) do upgradu nejde.
        let k = parse_pip_k_aktualizaci(r#"[{"name": "Django", "version": "5.1", "latest_version": "5.1.4"}, {"name": "mytool", "version": "0.1", "latest_version": "9.0", "editable_project_location": "C:\\src\\mytool"}]"#).unwrap();
        assert_eq!(k, ["django"]);
        assert_eq!(
            o.get("typing-extensions").map(String::as_str),
            Some("4.12.2")
        );
        assert_eq!(pip_jmeno("Typing.Extensions"), "typing-extensions");
        assert!(parse_pip_list("WARNING: něco").is_none());
    }

    #[test]
    fn cargo_install_list() {
        let t = "cargo-edit v0.12.2:\n    cargo-add.exe\n    cargo-rm.exe\nripgrep v14.1.0:\n    rg.exe\ntauri-cli v2.0.0 (https://github.com/tauri-apps/tauri#abcdef12):\n    cargo-tauri.exe\nmuj v0.1.0 (C:\\src\\muj):\n    muj.exe\n";
        let b = parse_cargo_list(t);
        assert_eq!(b.len(), 4);
        assert_eq!(
            (b[0].name.as_str(), b[0].version.as_deref()),
            ("cargo-edit", Some("0.12.2"))
        );
        assert_eq!(
            b[0].note.as_deref(),
            Some("spouští: cargo-add.exe, cargo-rm.exe")
        );
        assert_eq!(
            b[2].note.as_deref(),
            Some("https://github.com/tauri-apps/tauri#abcdef12 · spouští: cargo-tauri.exe")
        );
        assert_eq!(b[3].note.as_deref(), Some(r"C:\src\muj · spouští: muj.exe"));
        assert!(parse_cargo_list("").is_empty());
    }

    #[test]
    fn scoop_list_tabulka_i_stary_tvar() {
        let t = "Installed apps:\n\nName     Version          Source Updated             Info\n----     -------          ------ -------             ----\n7zip     24.08            main   2024-09-01 10:11:12\ngit      2.47.1.windows.1 main   2024-12-01 09:00:00\nvcredist 14.40            extras 2024-06-01 08:00:00 Global install\n\n";
        let b = parse_scoop_list(t);
        assert_eq!(b.len(), 3);
        assert_eq!(
            (b[1].name.as_str(), b[1].version.as_deref()),
            ("git", Some("2.47.1.windows.1"))
        );
        assert_eq!(b[1].note.as_deref(), Some("bucket main"));
        assert_eq!(b[2].note.as_deref(), Some("bucket extras · Global install"));
        let stary = "Installed apps:\n\n  7zip 19.00 [main]\n  git 2.26.2.windows.1 [main]\n";
        let b = parse_scoop_list(stary);
        assert_eq!(b.len(), 2);
        assert_eq!(b[0].note.as_deref(), Some("bucket main"));
    }

    #[test]
    fn choco_list_a_verze_argumentu() {
        let t = "Chocolatey v2.4.1\nchocolatey|2.4.1\ngit|2.47.1\nnodejs-lts|22.12.0\n3 packages installed.\n";
        let b = parse_choco_list(t);
        assert_eq!(b.len(), 3);
        assert_eq!(
            (b[1].name.as_str(), b[1].version.as_deref()),
            ("git", Some("2.47.1"))
        );
        assert_eq!(
            choco_list_args(Some("1.4.0")),
            &["list", "--local-only", "-r"]
        );
        assert_eq!(choco_list_args(Some("2.4.1")), &["list", "-r"]);
        assert_eq!(choco_list_args(None), &["list", "-r"]);
    }

    #[test]
    fn vcpkg_list() {
        let t = "zlib:x64-windows                                  1.3.1            A compression library\nfmt:x64-windows                                   10.2.1#1         Formatting library\nnic zajímavého\n";
        let b = parse_vcpkg_list(t);
        assert_eq!(b.len(), 2);
        assert_eq!(
            (
                b[1].name.as_str(),
                b[1].version.as_deref(),
                b[1].note.as_deref()
            ),
            ("fmt", Some("10.2.1#1"), Some("x64-windows"))
        );
    }

    #[test]
    fn velikost_bez_odkazu() {
        let d = std::env::temp_dir().join(format!("winsent-vel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("a/b")).unwrap();
        std::fs::write(d.join("a/x.bin"), [0u8; 100]).unwrap();
        std::fs::write(d.join("a/b/y.bin"), [0u8; 23]).unwrap();
        assert_eq!(
            velikost_slozky(&d, Duration::from_secs(5), 1000),
            (123, 2, false)
        );
        let (_, _, useknuto) = velikost_slozky(&d, Duration::from_secs(5), 1);
        assert!(useknuto);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Skutečný výpis na tomhle stroji (jen čtecí příkazy, bez sítě).
    /// `cargo test -p ui -- --ignored knihovny_naostro --nocapture`
    #[test]
    #[ignore]
    fn knihovny_naostro() {
        let t = Instant::now();
        let d = knihovny(true);
        println!("knihovny: {} ms", t.elapsed().as_millis());
        for m in &d.managers {
            println!(
                "  {} [{}]: {} balíčků{}{}",
                m.name,
                m.id,
                m.packages.len(),
                m.error
                    .as_ref()
                    .map(|e| format!(" — chyba: {e}"))
                    .unwrap_or_default(),
                if m.caches.is_empty() {
                    String::new()
                } else {
                    format!(
                        " · mezipaměti: {}",
                        m.caches
                            .iter()
                            .map(|c| c.label.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }
            );
        }
        let t = Instant::now();
        for v in velikosti(true) {
            println!(
                "  {}: {:.1} MB, {} souborů{}",
                v.id,
                v.bytes as f64 / 1e6,
                v.files,
                if v.truncated { " (useknuto)" } else { "" }
            );
        }
        println!("velikosti: {} ms", t.elapsed().as_millis());
    }
}
