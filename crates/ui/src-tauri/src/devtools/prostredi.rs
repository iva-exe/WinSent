//! Dev tools → Prostředí: PATH a proměnné prostředí důležité pro vývoj
//! tak, jak je uvidí NOVĚ otevřený terminál (systém, pak uživatel — z
//! registru, ne z procesu UI). Jen čtení: žádná proměnná se tu nemění.
//!
//! Hlásí, co se v praxi kazí: složky PATH, které neexistují, tutéž složku
//! víckrát a programy, které zastíní dřívější složka (dva `python.exe`
//! na PATH — terminál spustí vždy ten první).

use super::*;

// ─────────────────────────────── DTO ───────────────────────────────

/// Odpověď `query_dev_environment`.
#[derive(Debug, Clone, Serialize)]
pub struct ProstrediDto {
    pub path: Vec<PolozkaPath>,
    pub vars: Vec<PromennaDto>,
    pub scanned_ts: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PolozkaPath {
    /// Pořadí v PATH nového terminálu (od 1).
    pub pos: u32,
    /// system | user
    pub scope: &'static str,
    /// Jak je zapsaná v registru (s `%PROMENNA%`).
    pub raw: String,
    /// Rozbalená.
    pub dir: String,
    pub exists: bool,
    /// Stejná složka už je dřív na pozici… (duplicita).
    pub duplicate_of: Option<u32>,
    /// Programy z téhle složky, které terminál nespustí, protože stejné
    /// jméno je v dřívější složce.
    pub shadowed: Vec<Zastineni>,
    /// Zastíněných je víc, než se posílá.
    pub shadowed_total: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Zastineni {
    /// Jméno souboru (git.exe).
    pub name: String,
    /// Pozice složky PATH, která vyhraje.
    pub by_pos: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PromennaDto {
    pub name: String,
    /// system | user
    pub scope: &'static str,
    pub value: String,
    /// Části hodnoty, které vypadají jako cesta a neexistují.
    pub missing: Vec<String>,
    /// Uživatelská přebíjí systémovou se stejným jménem.
    pub overridden: bool,
}

/// Proměnné, na kterých vývojové nástroje závisí.
const VYVOJOVE: &[&str] = &[
    "JAVA_HOME",
    "JDK_HOME",
    "JRE_HOME",
    "CLASSPATH",
    "MAVEN_HOME",
    "M2_HOME",
    "GRADLE_HOME",
    "GRADLE_USER_HOME",
    "ANDROID_HOME",
    "ANDROID_SDK_ROOT",
    "PYTHONPATH",
    "PYTHONHOME",
    "PIPX_HOME",
    "PIPX_BIN_DIR",
    "CONDA_PREFIX",
    "VIRTUAL_ENV",
    "CARGO_HOME",
    "RUSTUP_HOME",
    "RUSTUP_TOOLCHAIN",
    "NODE_PATH",
    "NODE_OPTIONS",
    "NVM_HOME",
    "NVM_SYMLINK",
    "PNPM_HOME",
    "BUN_INSTALL",
    "DENO_INSTALL",
    "DENO_DIR",
    "GOPATH",
    "GOROOT",
    "GOBIN",
    "DOTNET_ROOT",
    "NUGET_PACKAGES",
    "VCPKG_ROOT",
    "CMAKE_PREFIX_PATH",
    "CC",
    "CXX",
    "INCLUDE",
    "LIB",
    "MSYS2_PATH_TYPE",
    "ChocolateyInstall",
    "SCOOP",
    "SCOOP_GLOBAL",
    "PATHEXT",
];

/// Kolik zastíněných jmen se pošle na jednu složku.
const MAX_ZASTINENYCH: usize = 60;

// ───────────────────────────── výpočet ─────────────────────────────

/// Rozdělí PATH z registru na položky (prázdné a uvozovky pryč).
fn polozky(text: &str) -> Vec<String> {
    text.split(';')
        .map(|s| s.trim().trim_matches('"').to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Vypadá část hodnoty jako cesta na disku (C:\…, \\server\…)?
fn je_cesta(s: &str) -> bool {
    let b = s.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/'))
        || s.starts_with(r"\\")
}

/// Složky PATH: pořadí, duplicity, existence a zastínění. `obsah` vrací
/// jména souborů ve složce (malými písmeny); síťové složky se nečtou.
fn sestav_path(
    vstup: &[(&'static str, String, String)],
    pathext: &[String],
    obsah: &dyn Fn(&str) -> Option<Vec<String>>,
) -> Vec<PolozkaPath> {
    let mut videne: HashMap<String, u32> = HashMap::new();
    // jméno programu (malými, s příponou) → pozice složky, kde je poprvé
    let mut vitezove: HashMap<String, u32> = HashMap::new();
    let mut out = Vec::new();
    for (i, (scope, raw, dir)) in vstup.iter().enumerate() {
        let pos = i as u32 + 1;
        let k = norm(Path::new(dir));
        let duplicate_of = videne.get(&k).copied();
        videne.entry(k.clone()).or_insert(pos);
        let soubory = if k.starts_with(r"\\") {
            None
        } else {
            obsah(dir)
        };
        let exists = soubory.is_some() || (k.starts_with(r"\\") && Path::new(dir).is_dir());
        let mut shadowed = Vec::new();
        let mut shadowed_total = 0u32;
        if duplicate_of.is_none() {
            let mut jmena: Vec<&String> = soubory
                .iter()
                .flatten()
                .filter(|f| pathext.iter().any(|e| f.ends_with(e.as_str())))
                .collect();
            jmena.sort();
            for f in jmena {
                // Terminál hledá jméno bez přípony: „git“ najde git.exe
                // i git.cmd — vyhrává první složka, ve které je kterékoli.
                let stem = f.rsplit_once('.').map(|(s, _)| s).unwrap_or(f).to_string();
                match vitezove.get(&stem) {
                    Some(&by) if by != pos => {
                        shadowed_total += 1;
                        if shadowed.len() < MAX_ZASTINENYCH {
                            shadowed.push(Zastineni {
                                name: f.clone(),
                                by_pos: by,
                            });
                        }
                    }
                    Some(_) => {}
                    None => {
                        vitezove.insert(stem, pos);
                    }
                }
            }
        }
        out.push(PolozkaPath {
            pos,
            scope,
            raw: raw.clone(),
            dir: dir.clone(),
            exists,
            duplicate_of,
            shadowed,
            shadowed_total,
        });
    }
    out
}

fn chybejici(hodnota: &str) -> Vec<String> {
    hodnota
        .split(';')
        .map(|s| s.trim().trim_matches('"'))
        .filter(|s| je_cesta(s) && !s.starts_with(r"\\") && !s.contains('%') && !s.contains('*'))
        .filter(|s| !Path::new(s).exists())
        .map(str::to_string)
        .collect()
}

fn nacti() -> ProstrediDto {
    let env = Prostredi::nacti();
    let sys = registry::enum_values(HKEY_LOCAL_MACHINE, KLIC_SYS_ENV);
    let usr = registry::enum_values(HKEY_CURRENT_USER, "Environment");
    let hledej = |n: &str| env.prom(n);
    let path_z = |v: &[(String, String)], scope: &'static str| -> Vec<(&'static str, String, String)> {
        v.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("path"))
            .map(|(_, t)| {
                polozky(t)
                    .into_iter()
                    .map(|raw| {
                        let dir = rozbal(&raw, &hledej);
                        (scope, raw, dir)
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut vstup = path_z(&sys, "system");
    vstup.extend(path_z(&usr, "user"));
    let obsah = |d: &str| -> Option<Vec<String>> {
        let rd = std::fs::read_dir(d).ok()?;
        Some(
            rd.flatten()
                .filter_map(|e| e.file_name().to_str().map(|s| s.to_lowercase()))
                .collect(),
        )
    };
    let path = sestav_path(&vstup, &env.pathext, &obsah);

    let mut vars = Vec::new();
    for (seznam, scope) in [(&sys, "system"), (&usr, "user")] {
        for (n, v) in seznam.iter() {
            if !VYVOJOVE.iter().any(|x| x.eq_ignore_ascii_case(n)) {
                continue;
            }
            let value = rozbal(v, &hledej);
            vars.push(PromennaDto {
                name: n.clone(),
                scope,
                missing: chybejici(&value),
                value,
                overridden: scope == "system"
                    && usr.iter().any(|(k, _)| k.eq_ignore_ascii_case(n)),
            });
        }
    }
    vars.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.scope.cmp(b.scope))
    });
    ProstrediDto {
        path,
        vars,
        scanned_ts: ted(),
    }
}

/// PATH a vývojové proměnné prostředí (jen čtení, z registru).
#[tauri::command]
pub async fn query_dev_environment() -> Result<ProstrediDto, String> {
    crate::v_poolu(nacti).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_duplicity_a_zastineni() {
        let vstup = vec![
            ("system", r"C:\A".to_string(), r"C:\A".to_string()),
            ("system", r"%X%\B".to_string(), r"C:\B".to_string()),
            ("user", r"c:\a\".to_string(), r"c:\a\".to_string()),
            ("user", r"C:\Chybi".to_string(), r"C:\Chybi".to_string()),
        ];
        let pathext = vec![".exe".to_string(), ".cmd".to_string()];
        let obsah = |d: &str| -> Option<Vec<String>> {
            match d {
                r"C:\A" | r"c:\a\" => Some(vec!["git.exe".into(), "readme.txt".into()]),
                r"C:\B" => Some(vec!["git.cmd".into(), "node.exe".into()]),
                _ => None,
            }
        };
        let p = sestav_path(&vstup, &pathext, &obsah);
        assert_eq!(p.len(), 4);
        assert_eq!(p[1].raw, r"%X%\B");
        assert_eq!(
            p[1].shadowed,
            vec![Zastineni {
                name: "git.cmd".into(),
                by_pos: 1
            }]
        );
        assert_eq!(p[2].duplicate_of, Some(1));
        assert!(p[2].shadowed.is_empty(), "duplicita se nepočítá podruhé");
        assert!(!p[3].exists);
        assert!(p[0].exists && p[0].shadowed.is_empty());
    }

    #[test]
    fn chybejici_cesty_v_promenne() {
        let m = chybejici(r"C:\Windows;C:\urcite\neexistuje\x;.;%FOO%\bin;\\server\share");
        assert_eq!(m, vec![r"C:\urcite\neexistuje\x".to_string()]);
        assert!(je_cesta(r"D:/x") && !je_cesta("1") && !je_cesta("abc"));
    }
}
