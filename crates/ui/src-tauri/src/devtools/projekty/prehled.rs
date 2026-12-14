//! Dev tools → Projekty: přehled gitu přes všechny repozitáře a rychlé
//! akce nad jedním projektem (IDE, terminál, složka, stránka repozitáře).
//!
//! Přehled jen čte: `git for-each-ref` nad místními větvemi (bez fetch,
//! „napřed/pozadu“ je vůči poslednímu fetch, který udělal uživatel sám).
//! Pouští se na kliknutí, nikdy sám.
//!
//! Akce spouští programy uživatele jen na jeho kliknutí. Z UI přijde id
//! projektu (klíč do cache) a jméno akce z pevného seznamu; cesty,
//! programy i adresa repozitáře jsou vždy naše. Adresa se otevře jen
//! https na github.com / gitlab.com / bitbucket.org a skládá se z adresy
//! remote, ze které už `bez_udaju` odstranil jméno a heslo.

use super::*;

// ─────────────────────────────── DTO ───────────────────────────────

/// Odpověď `query_dev_git_overview`.
#[derive(Debug, Clone, Serialize)]
pub struct GitPrehledDto {
    pub repos: Vec<RepoPrehled>,
    pub scanned_ts: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct RepoPrehled {
    pub id: String,
    pub name: String,
    pub path: String,
    pub status: Option<GitSouhrn>,
    /// Místní větve od naposledy změněné.
    pub branches: Vec<VetevPrehled>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct VetevPrehled {
    pub name: String,
    /// Datum posledního commitu větve (unix s).
    pub ts: i64,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// Upstream nastavený, ale na serveru už neexistuje.
    pub gone: bool,
    pub head: bool,
}

/// Odpověď `query_dev_project_actions`: co jde s projektem otevřít.
#[derive(Debug, Clone, Serialize)]
pub struct AkceProjektu {
    /// IDE, ve kterém se projekt otevře (viz `ide::vyber`); None = žádné.
    pub ide: Option<super::ide::IdeDto>,
    /// Ostatní nalezená IDE (nabídka u tlačítka), naposledy použité první.
    pub ides: Vec<super::ide::IdeDto>,
    /// "wt" (Windows Terminal) | "cmd"
    pub terminal: &'static str,
    /// Stránka repozitáře v prohlížeči (jen známé hostingy).
    pub remote: Option<String>,
}

// ───────────────────────────── přehled ─────────────────────────────

const REF_FORMAT: &str = "--format=%(refname:short)%1f%(committerdate:unix)%1f%(upstream:short)%1f%(upstream:track)%1f%(HEAD)%1e";

/// `git for-each-ref` s `REF_FORMAT` → větve.
fn parse_for_each_ref(b: &[u8]) -> Vec<VetevPrehled> {
    String::from_utf8_lossy(b)
        .split('\u{1e}')
        .filter_map(|z| {
            let z = z.trim_start_matches(['\r', '\n']);
            let p: Vec<&str> = z.split('\u{1f}').collect();
            if p.len() < 5 || p[0].is_empty() {
                return None;
            }
            let track = p[3];
            let cislo = |klic: &str| -> u32 {
                track
                    .split(['[', ']', ','])
                    .map(str::trim)
                    .find_map(|c| c.strip_prefix(klic))
                    .and_then(|n| n.trim().parse().ok())
                    .unwrap_or(0)
            };
            Some(VetevPrehled {
                name: p[0].to_string(),
                ts: p[1].trim().parse().unwrap_or(0),
                upstream: Some(p[2].to_string()).filter(|s| !s.is_empty()),
                ahead: cislo("ahead"),
                behind: cislo("behind"),
                gone: track.contains("gone"),
                head: p[4].trim() == "*",
            })
        })
        .collect()
}

static PREHLED: Mutex<Option<GitPrehledDto>> = Mutex::new(None);

fn prehled(force: bool) -> GitPrehledDto {
    if !force {
        if let Some(p) = PREHLED.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            return p;
        }
    }
    let d = projekty(false);
    let git = git_exe();
    let env = Prostredi::nacti();
    let repa: Vec<Projekt> = d.projects.into_iter().filter(|p| p.git.is_some()).collect();
    let repos = paralelne(repa, VLAKEN, |p| {
        let (branches, error) = match &git {
            None => (Vec::new(), Some("git nenalezen".to_string())),
            Some(g) => match super::git(
                g,
                &p.root,
                &["for-each-ref", "--sort=-committerdate", REF_FORMAT, "refs/heads"],
                8,
                &env,
            ) {
                Ok(b) => (parse_for_each_ref(&b), None),
                Err(e) => (Vec::new(), Some(e)),
            },
        };
        RepoPrehled {
            id: p.id,
            name: p.name,
            path: p.path,
            status: p.git,
            branches,
            error,
        }
    });
    let out = GitPrehledDto {
        repos,
        scanned_ts: ted(),
    };
    *PREHLED.lock().unwrap_or_else(|e| e.into_inner()) = Some(out.clone());
    out
}

// ─────────────────────────────── akce ───────────────────────────────

/// Adresa remote → https stránka repozitáře. Jen github.com, gitlab.com,
/// bitbucket.org a jen cesta z bezpečných znaků; cokoli jiného None.
fn web_repozitare(url: &str) -> Option<String> {
    let u = url.trim();
    let (host, cesta) = if let Some(z) = u
        .strip_prefix("https://")
        .or_else(|| u.strip_prefix("http://"))
        .or_else(|| u.strip_prefix("ssh://"))
        .or_else(|| u.strip_prefix("git://"))
    {
        let (autorita, cesta) = z.split_once('/')?;
        let host = autorita.rsplit('@').next()?;
        // ssh://git@github.com:22/x — port pryč.
        (host.split(':').next()?.to_string(), cesta.to_string())
    } else {
        // scp tvar git@github.com:uzivatel/repo.git
        let (pred, cesta) = u.split_once(':')?;
        if pred.len() < 3 || cesta.starts_with('\\') || cesta.starts_with('/') {
            return None;
        }
        (pred.rsplit('@').next()?.to_string(), cesta.to_string())
    };
    let host = host.to_ascii_lowercase();
    if !matches!(host.as_str(), "github.com" | "gitlab.com" | "bitbucket.org") {
        return None;
    }
    let cesta = cesta.trim_end_matches('/');
    let cesta = cesta.strip_suffix(".git").unwrap_or(cesta);
    let ok = cesta.split('/').count() >= 2
        && cesta.split('/').all(|c| {
            !c.is_empty()
                && c != "."
                && c != ".."
                && c.chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-' | '~'))
        });
    ok.then(|| format!("https://{host}/{cesta}"))
}

/// Remote projektu: přednost má `origin`. Z detailu v cache, jinak jeden
/// `git remote -v`.
fn remote_projektu(id: &str, root: &Path) -> Option<String> {
    let z_cache = s_cache(|c| c.detaily.get(id).and_then(|d| d.git.clone()).map(|g| g.remotes));
    let remotes = match z_cache {
        Some(r) => r,
        None => {
            let g = git_exe()?;
            let env = Prostredi::nacti();
            super::git(&g, root, &["remote", "-v"], 5, &env)
                .map(|b| parse_remotes(&String::from_utf8_lossy(&b)))
                .ok()?
        }
    };
    remotes
        .iter()
        .find(|r| r.name == "origin")
        .or_else(|| remotes.first())
        .and_then(|r| web_repozitare(&r.url))
}

fn windows_terminal(env: &Prostredi) -> Option<PathBuf> {
    env.najdi("wt").into_iter().map(|(p, _)| p).next()
}

fn akce_projektu(id: &str) -> Result<AkceProjektu, String> {
    let (root, je_git) = koren_projektu(id)?;
    let env = Prostredi::nacti();
    let (ide, ides) = super::ide::ide_akce(id);
    Ok(AkceProjektu {
        ide,
        ides,
        terminal: if windows_terminal(&env).is_some() { "wt" } else { "cmd" },
        remote: je_git.then(|| remote_projektu(id, &root)).flatten(),
    })
}

/// Spustí akci. Programy dostanou jen kořen projektu z cache.
/// `ide` = id IDE z nabídky (jen u akce `ide`); jinak se vybere samo.
fn otevri(id: &str, akce: &str, ide: Option<&str>) -> Result<(), String> {
    let (root, je_git) = koren_projektu(id)?;
    let env = Prostredi::nacti();
    match akce {
        "ide" => super::ide::otevri_projekt(id, ide),
        "folder" => super::ide::otevri_slozku(&root, &env),
        "terminal" => otevri_terminal(&root, &env),
        "remote" => {
            if !je_git {
                return Err("Projekt není git repozitář".into());
            }
            let url = remote_projektu(id, &root)
                .ok_or("Repozitář nemá remote na GitHubu, GitLabu ani Bitbucketu")?;
            otevri_url(&url)
        }
        _ => Err(format!("Neznámá akce: {akce}")),
    }
}

/// Terminál ve složce (kořen projektu, nebo složka ze stromu).
pub(super) fn otevri_terminal(dir: &Path, env: &Prostredi) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let mut c = match windows_terminal(env) {
        Some(wt) => {
            // Cestu do argv ne: wt dělí každý argument na neescapovaném `;`
            // (i v uvozovkách) a zbytek bere jako další příkaz. Složku nese
            // current_dir níž, `-d .` = „aktuální adresář“.
            let mut c = Command::new(wt);
            c.args(["-d", "."]);
            c
        }
        None => {
            // CREATE_NEW_CONSOLE: vlastní okno konzole, ne zděděné.
            let mut c = Command::new(proc_env("SystemRoot").join(r"System32\cmd.exe"));
            c.arg("/k").creation_flags(0x0000_0010);
            c
        }
    };
    c.current_dir(dir);
    env.aplikuj(&mut c);
    c.spawn().map(|_| ()).map_err(|e| format!("Terminál se nespustil: {e}"))
}

fn otevri_url(url: &str) -> Result<(), String> {
    use windows::core::HSTRING;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let open = HSTRING::from("open");
    let file = HSTRING::from(url);
    // SAFETY: oba řetězce žijí přes celé volání.
    let rc = unsafe { ShellExecuteW(None, &open, &file, None, None, SW_SHOWNORMAL) };
    if rc.0 as usize > 32 {
        Ok(())
    } else {
        Err(format!("prohlížeč se nepodařilo otevřít (kód {})", rc.0 as usize))
    }
}

// ─────────────────────────── Tauri příkazy ───────────────────────────

/// Přehled gitu přes všechny repozitáře (větve, napřed/pozadu). Na kliknutí.
#[tauri::command]
pub async fn query_dev_git_overview(force: Option<bool>) -> Result<GitPrehledDto, String> {
    let force = force.unwrap_or(false);
    crate::v_poolu(move || prehled(force)).await
}

/// Co jde s projektem otevřít (IDE, terminál, stránka repozitáře).
#[tauri::command]
pub async fn query_dev_project_actions(id: String) -> Result<AkceProjektu, String> {
    crate::v_poolu(move || akce_projektu(&id)).await?
}

/// Otevře projekt: `action` = ide | terminal | folder | remote. Jen na
/// kliknutí. `ide` = id IDE z nabídky (jinak nejlepší pro projekt).
#[tauri::command]
pub async fn dev_project_open(id: String, action: String, ide: Option<String>) -> Result<(), String> {
    crate::v_poolu(move || otevri(&id, &action, ide.as_deref())).await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vetve_z_for_each_ref() {
        let b = "main\u{1f}1765700000\u{1f}origin/main\u{1f}[ahead 2, behind 1]\u{1f}*\u{1e}\n\
feature/x\u{1f}1765600000\u{1f}\u{1f}\u{1f} \u{1e}\n\
stara\u{1f}1700000000\u{1f}origin/stara\u{1f}[gone]\u{1f} \u{1e}\n";
        let v = parse_for_each_ref(b.as_bytes());
        assert_eq!(v.len(), 3);
        assert_eq!(
            v[0],
            VetevPrehled {
                name: "main".into(),
                ts: 1765700000,
                upstream: Some("origin/main".into()),
                ahead: 2,
                behind: 1,
                gone: false,
                head: true,
            }
        );
        assert_eq!(v[1].upstream, None);
        assert!(!v[1].head);
        assert!(v[2].gone);
        assert_eq!((v[2].ahead, v[2].behind), (0, 0));
    }

    #[test]
    fn stranka_repozitare_jen_znamy_hosting() {
        assert_eq!(
            web_repozitare("https://github.com/iva-exe/WinSent.git").as_deref(),
            Some("https://github.com/iva-exe/WinSent")
        );
        assert_eq!(
            web_repozitare("git@github.com:iva-exe/KeyPad.git").as_deref(),
            Some("https://github.com/iva-exe/KeyPad")
        );
        assert_eq!(
            web_repozitare("ssh://git@gitlab.com:22/skupina/podskupina/repo.git").as_deref(),
            Some("https://gitlab.com/skupina/podskupina/repo")
        );
        assert_eq!(
            web_repozitare("https://bitbucket.org/tym/repo/").as_deref(),
            Some("https://bitbucket.org/tym/repo")
        );
        // Cizí host, místní cesta, podezřelé znaky → nic.
        assert_eq!(web_repozitare("https://example.com/a/b.git"), None);
        assert_eq!(web_repozitare("https://github.com.evil.cz/a/b"), None);
        assert_eq!(web_repozitare(r"C:\repo\x.git"), None);
        assert_eq!(web_repozitare("D:/repo/x"), None);
        assert_eq!(web_repozitare("https://github.com/a/b?x=1"), None);
        assert_eq!(web_repozitare("https://github.com/a/b\"&calc"), None);
        assert_eq!(web_repozitare("https://github.com/a/../b"), None);
        assert_eq!(web_repozitare("https://github.com/jen-uzivatel"), None);
    }
}
