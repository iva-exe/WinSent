//! Odinstalace jedné konkrétní instalace nástroje.
//!
//! Cestu volí hostitel z pevného seznamu podle toho, kdo instalaci
//! spravuje; z UI přichází jen klíč instalace. Odinstaluje vždy správce
//! (winget, Scoop, npm, rustup…) nebo odinstalátor výrobce z „Aplikací
//! a funkcí“. Smazat smí WinSent sám jedině samostatnou složku, kterou
//! nikdo nespravuje — a jen do koše (`cesty`).
//!
//! „Kdo ji spravuje“ z detekce a z kontroly verzí je odhad (winget
//! i Chocolatey se párují podle čísla verze). K zobrazení stačí, k mazání
//! ne: dvě Javy 21.0.2 od různých výrobců by si odinstalátor prohodily.
//! Správce proto smí odebrat jen instalaci, u které je prokázané, že je
//! jeho; jinak má přednost odinstalátor z registru, nebo se odmítne.
//!
//! Příkaz výrobce z registru se nikdy nepředá shellu: rozebere se na
//! program a argumenty, MSI se volá jen s ověřeným GUID a skripty
//! (powershell, cmd, rundll32…) se odmítnou.

use super::beh::{Akce, Argumenty, Krok, Plan};
use super::cesty::{self, Mista};
use super::vysledek::Rodina;
use super::*;

/// Koš u řádku instalace.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct OdinstInfo {
    pub mozne: bool,
    /// Proč to nejde (nápověda u zašedlého koše).
    pub duvod: Option<String>,
    /// Spravuje ji Visual Studio Installer — nabídnout jeho otevření.
    pub vs: bool,
    /// Složka, která půjde do koše (jen u instalací bez odinstalátoru) —
    /// UI ji ještě ověří proti svým značkám ochrany.
    pub kos: Option<String>,
}

// ───────────────────── odinstalátor z registru ─────────────────────

#[derive(Debug, Clone, PartialEq)]
pub(super) enum ArpPrikaz {
    /// `msiexec /x {GUID}`
    Msi(String),
    Program { exe: String, args: String },
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ArpOdinst {
    pub nazev: String,
    pub prikaz: ArpPrikaz,
}

/// Co o instalaci říkají „Aplikace a funkce“ kromě příkazu odinstalátoru.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct ArpStav {
    /// Jediná položka, pod kterou spadá jen tahle instalace — i když její
    /// odinstalátor WinSent spustit neumí.
    pub jmeno: Option<String>,
    /// Složka té položky. Bývá širší než nástroj v ní (C:\msys64 ×
    /// C:\msys64\ucrt64) a odinstalátor odebere celou.
    pub misto: Option<PathBuf>,
    /// Proč ji Windows odebrat nedovolí.
    pub zamek: Option<String>,
    /// Položka téhož nástroje a verze bez zapsané složky, která k žádné
    /// jiné instalaci nepatří: nejspíš instalátor spuštěný do vlastní
    /// složky. Do koše taková nesmí — zůstala by v systému zapsaná.
    pub mimo: Option<String>,
    /// Leží tam, kam instalují instalátory.
    pub instalovana: bool,
}

/// `{3B8900EE-7FD0-478F-B473-273420E55146}`
fn je_guid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 38
        && b[0] == b'{'
        && b[37] == b'}'
        && b[1..37].iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// Rozebere UninstallString. Err = proč ho WinSent nespustí.
pub(super) fn rozeber(text: &str, msi: bool, produkt: &str) -> Result<ArpPrikaz, &'static str> {
    if msi && je_guid(produkt) {
        return Ok(ArpPrikaz::Msi(produkt.to_string()));
    }
    let t = text.trim();
    if t.is_empty() {
        return Err("odinstalátor v systému není zapsaný");
    }
    if t.chars().any(char::is_control) || t.contains('%') {
        return Err("zápis odinstalátoru je nečitelný");
    }
    let (exe, args) =
        crate::uninstall::split_command(t).ok_or("odinstalátor není program (.exe)")?;
    let jmeno = exe.rsplit(['\\', '/']).next().unwrap_or("").to_lowercase();
    if matches!(jmeno.as_str(), "msiexec.exe" | "msiexec") {
        // Jen /X nebo /I s GUID; vlastnosti navíc (`REMOVE=ALL TRANSFORMS=…`)
        // se nepřebírají.
        let velke = args.to_ascii_uppercase();
        let a = velke.find('{').ok_or("odinstalátor MSI nemá kód produktu")?;
        let guid = velke.get(a..a + 38).filter(|g| je_guid(g));
        let prepinac = velke[..a].trim();
        return match guid {
            Some(g) if matches!(prepinac, "/X" | "/I" | "-X" | "-I") => {
                Ok(ArpPrikaz::Msi(g.to_string()))
            }
            _ => Err("odinstalátor MSI nemá platný kód produktu"),
        };
    }
    const HOSTITELE: &[&str] = &[
        "cmd",
        "powershell",
        "pwsh",
        "rundll32",
        "regsvr32",
        "wscript",
        "cscript",
        "mshta",
        "conhost",
        "wt",
        "bash",
        "explorer",
        "msbuild",
        "forfiles",
        "wmic",
    ];
    if HOSTITELE.contains(&jmeno.trim_end_matches(".exe")) {
        return Err("odinstalátor je skript, který WinSent nespouští");
    }
    let absolutni = exe.get(1..3).is_some_and(|s| s == r":\")
        && exe.starts_with(|c: char| c.is_ascii_alphabetic());
    if !absolutni || !jmeno.ends_with(".exe") || exe.contains("..") || exe.contains(['"', '/']) {
        return Err("odinstalátor nemá plnou cestu k programu");
    }
    Ok(ArpPrikaz::Program { exe, args })
}

/// Jak se nástroj jmenuje v „Aplikacích a funkcích“ (začátek jména).
fn jmena_arp(nastroj: &str) -> &'static [&'static str] {
    match nastroj {
        "git" => &["git"],
        "gh" => &["github cli"],
        "node" => &["node.js"],
        "python" => &[
            "python 2",
            "python 3",
            "pypy",
            "miniconda",
            "anaconda",
            "miniforge",
        ],
        "java" => &[
            "java",
            "jdk",
            "openjdk",
            "oracle jdk",
            "adoptopenjdk",
            "eclipse temurin",
            "temurin",
            "azul zulu",
            "zulu",
            "amazon corretto",
            "microsoft build of openjdk",
            "liberica",
            "bellsoft",
            "ibm semeru",
            "graalvm",
            "sapmachine",
        ],
        "go" => &["go programming language"],
        "dotnet" => &[
            "microsoft .net",
            "microsoft windows desktop runtime",
            "microsoft asp.net core",
        ],
        "rustup" => &["rustup"],
        "rust" => &["rust"],
        "bun" => &["bun"],
        "deno" => &["deno"],
        "cmake" => &["cmake"],
        "llvm" => &["llvm"],
        "mingw" => &["mingw", "msys2", "winlibs"],
        "docker" => &["docker desktop"],
        "ninja" => &["ninja"],
        "pnpm" => &["pnpm"],
        "yarn" => &["yarn"],
        _ => &[],
    }
}

/// Sedí jméno na začátku jako celé slovo (`git` ≠ `gitea`, `java` ≠
/// `javascript`)? „Python 3“ smí pokračovat číslicí (3.12).
fn jmeno_sedi(nastroj: &str, arp: &str) -> bool {
    let a = arp.trim().to_lowercase();
    jmena_arp(nastroj).iter().any(|j| {
        a.strip_prefix(j)
            .is_some_and(|z| !z.starts_with(|c: char| c.is_alphabetic()))
    })
}

/// .NET: SDK a běhová prostředí mají stejná čísla verzí — rozhoduje složka.
fn druh_dotnetu_sedi(cesta: &str, arp: &str) -> bool {
    let a = arp.to_lowercase();
    if cesta.contains(r"\sdk") {
        a.contains(".net") && a.contains("sdk")
    } else if cesta.contains("windowsdesktop") {
        a.contains("windows desktop runtime")
    } else if cesta.contains("aspnetcore") {
        a.contains("asp.net core")
    } else {
        a.contains(".net runtime") || a.contains(".net core runtime")
    }
}

/// Instalace na místě, kam instalují instalátory (ne nvm, ne zip).
fn instalovana(n: &Nalez) -> bool {
    je_v_program_files(&n.root)
        || pod(
            &norm(&n.root),
            &norm(&proc_env("LOCALAPPDATA").join("Programs")),
        )
}

/// Odinstalátor, pod který spadá PRÁVĚ tahle instalace. Radši žádný než
/// cizí: JDK přibalené v Android Studiu má v registru Android Studio.
pub(super) fn arp_pro(n: &Nalez, moje: &[&Nalez], ctx: &KontextZdroje) -> Option<ArpOdinst> {
    let a = najdi_arp(n, moje, ctx).filter(|a| a.zamek.is_none())?;
    let prikaz = rozeber(a.uninstall.as_deref().unwrap_or(""), a.msi, &a.produkt).ok()?;
    Some(ArpOdinst {
        nazev: a.nazev.clone(),
        prikaz,
    })
}

pub(super) fn arp_stav(n: &Nalez, moje: &[&Nalez], ctx: &KontextZdroje) -> ArpStav {
    let a = najdi_arp(n, moje, ctx);
    ArpStav {
        jmeno: a.map(|a| a.nazev.clone()),
        misto: a
            .filter(|a| !a.misto.is_empty())
            .map(|a| PathBuf::from(&a.misto_puvodni)),
        zamek: a.and_then(|a| a.zamek.clone()),
        mimo: if a.is_none() {
            registrovana_jinde(n, moje, ctx)
        } else {
            None
        },
        instalovana: instalovana(n),
    }
}

/// Položky „Aplikací a funkcí“, které můžou patřit tomuhle nástroji.
fn vhodne_arp<'a>(n: &Nalez, ctx: &'a KontextZdroje) -> Vec<&'a Arp> {
    let p = norm(&n.path);
    ctx.arp
        .iter()
        .filter(|a| !a.system && jmeno_sedi(n.tool, &a.nazev))
        .filter(|a| n.tool != "dotnet" || druh_dotnetu_sedi(&p, &a.nazev))
        .collect()
}

/// Sedí verze instalace na položku (podle verze, nebo podle jména)?
fn verze_arp_sedi(v: &str, a: &Arp) -> bool {
    a.verze.as_deref().is_some_and(|av| verze_sedi(v, av))
        || a.nazev.split([' ', '(', ')']).any(|s| s == v)
}

/// Instalátory Node.js a python.org složku nezapisují. Když má systém
/// položku téhle verze a žádná jiná instalace k ní nepatří, je to skoro
/// jistě tahle — jen v nezvyklé složce. Neznámá verze = radši taky ano.
fn registrovana_jinde(n: &Nalez, moje: &[&Nalez], ctx: &KontextZdroje) -> Option<String> {
    vhodne_arp(n, ctx)
        .into_iter()
        .filter(|a| a.misto.is_empty())
        .filter(|a| n.verze.as_deref().is_none_or(|v| verze_arp_sedi(v, a)))
        .find(|a| {
            !moje
                .iter()
                .any(|x| najdi_arp(x, moje, ctx).is_some_and(|b| std::ptr::eq(*a, b)))
        })
        .map(|a| a.nazev.clone())
}

/// Jediná položka, pod kterou spadá právě tahle instalace.
fn najdi_arp<'a>(n: &Nalez, moje: &[&Nalez], ctx: &'a KontextZdroje) -> Option<&'a Arp> {
    let (p, r) = (norm(&n.path), norm(&n.root));
    let vhodne = vhodne_arp(n, ctx);
    fn jediny(v: Vec<&Arp>) -> Option<&Arp> {
        (v.len() == 1).then(|| v[0])
    }

    // 1) Podle složky; pod položkou nesmí ležet jiná instalace téhož.
    let pod_mistem = |misto: &str| {
        let mut k: Vec<String> = moje
            .iter()
            .map(|x| norm(&x.root))
            .filter(|x| pod(x, misto))
            .collect();
        k.sort();
        k.dedup();
        k.len()
    };
    let podle_mista: Vec<&Arp> = vhodne
        .iter()
        .copied()
        .filter(|a| pod(&r, &a.misto) || pod(&p, &a.misto))
        .collect();
    if !podle_mista.is_empty() {
        return jediny(podle_mista).filter(|a| pod_mistem(&a.misto) == 1);
    }
    // 2) Bez složky (MSI Node.js, python.org, .NET) podle verze — jen
    // u instalací na místech, kam instalátory instalují, a jen když je
    // shoda na obou stranách jediná.
    let v = n.verze.as_deref()?;
    let slozka_druhu = |x: &Nalez| x.path.parent().map(norm).unwrap_or_default();
    let stejnych = moje
        .iter()
        .filter(|x| instalovana(x) && x.verze.as_deref() == Some(v))
        .filter(|x| n.tool != "dotnet" || slozka_druhu(x) == slozka_druhu(n))
        .count();
    if !instalovana(n) || stejnych != 1 {
        return None;
    }
    let x86 = pod(&r, &norm(&proc_env("ProgramFiles(x86)")));
    let podle_verze: Vec<&Arp> = vhodne
        .iter()
        .copied()
        .filter(|a| a.misto.is_empty())
        .filter(|a| verze_arp_sedi(v, a))
        .filter(|a| {
            let j = a.nazev.to_lowercase();
            !(x86 && (j.contains("x64") || j.contains("64-bit")))
                && (x86 || !(j.contains("x86") || j.contains("32-bit")))
        })
        .collect();
    jediny(podle_verze)
}

// ─────────────────────────── volba cesty ───────────────────────────

/// Kdo a jak instalaci odebere.
#[derive(Debug, Clone, PartialEq)]
enum Cesta {
    /// Příkaz správce (argv z pevné šablony).
    Prikaz {
        argv: Vec<String>,
        instalator: bool,
    },
    Arp(ArpOdinst),
    /// Samostatná složka do koše.
    Kos,
}

#[derive(Debug)]
struct Ne {
    duvod: String,
    vs: bool,
}

fn ne<T>(duvod: impl Into<String>) -> Result<T, Ne> {
    Err(Ne {
        duvod: duvod.into(),
        vs: false,
    })
}

/// Balíček npm, kterým se nástroj instaluje.
fn balik_npm(nastroj: &str) -> Option<&str> {
    matches!(nastroj, "npm" | "pnpm" | "yarn" | "bun" | "deno").then_some(nastroj)
}

/// `…\Python312\Scripts\cmake.exe` — nástroj nainstalovaný pipem.
fn je_v_scripts(path: &str) -> bool {
    Path::new(path)
        .parent()
        .and_then(|d| d.file_name())
        .is_some_and(|n| n.eq_ignore_ascii_case("Scripts"))
}

/// Jediné místo, kde vzniká odinstalační příkaz: pevné šablony, cesty ze
/// skenu a jména, která prošla `platne_id`.
fn zvol(tools: &[DevTool], tool: &DevTool, inst: &DevInstall, m: &Mista) -> Result<Cesta, Ne> {
    let zdroj = inst.source.as_deref().unwrap_or("");
    let s = |x: &str| x.to_string();
    let cesta = |p: PathBuf| p.to_string_lossy().to_string();
    let p = norm(Path::new(&inst.path));
    let prikaz = |argv: Vec<String>, instalator| Ok(Cesta::Prikaz { argv, instalator });

    if tool.id == "msvc" || p.contains(r"\microsoft visual studio\") {
        return Err(Ne {
            duvod: "Je to součást Visual Studia — odebírá se ve Visual Studio Installeru".into(),
            vs: true,
        });
    }
    if zdroj == "Windows" || pod(&p, &m.systemroot) || tool.id == "wsl" {
        return ne("Je to součást Windows — spravuje se v Nastavení");
    }
    if tool.id == "winget" {
        return ne("winget je součást Windows (Instalační program aplikací)");
    }
    if zdroj == "Microsoft Store" || p.contains(r"\windowsapps\") {
        return ne("Je z Microsoft Storu — odebírá se v Nastavení → Aplikace");
    }
    if zdroj == "corepack" {
        return ne("Je to součást Node.js (Corepack) — samostatně se neodebírá");
    }
    if tool.id == "pip" {
        return ne("pip je součást svého Pythonu — odebere se s ním");
    }
    if tool.id == "cargo" {
        return ne("Cargo je součást Rustu — odebere se s toolchainem");
    }
    // Platí, ať ji spravuje kdokoli: winget i choco by jen pustily
    // odinstalátor, který Windows samy nenabízejí.
    if let Some(d) = &inst.arp_stav.zamek {
        return ne(d.clone());
    }
    if tool.id == "npm" {
        if inst.root.join("node.exe").is_file() {
            return ne("npm je přibalené ke svému Node.js — odebere se s ním");
        }
        // Osiřelá složka verze nvm: nvm ji bez node.exe nezná.
        if zdroj == "nvm" {
            return do_kose(tools, tool, inst, m);
        }
    }
    if let Some(app) = zdroj.strip_prefix("scoop:") {
        if app.eq_ignore_ascii_case("scoop") {
            return ne("Scoop spravuje další programy — odebrat ho WinSent nenabízí");
        }
        if !platne_id(app) {
            return ne("Jméno aplikace ve Scoopu není platné");
        }
        let Some(e) = exe_nastroje(tools, "scoop") else {
            return ne("Scoop se nenašel");
        };
        let mut argv = vec![cesta(e), s("uninstall"), s(app)];
        // Aplikace nainstalovaná pro všechny (scoop install -g) — podle
        // stejného kořene, jaký bere detekce (i přes SCOOP_GLOBAL).
        if m.scoop.get(1).is_some_and(|s| pod(&p, s)) {
            argv.push(s("-g"));
        }
        return prikaz(argv, false);
    }
    if tool.id == "scoop" {
        return ne("Scoop spravuje další programy — odebrat ho WinSent nenabízí");
    }
    if tool.id == "choco" {
        return ne("Chocolatey spravuje další programy — odebrat ho WinSent nenabízí");
    }
    if let Some(pkg) = zdroj.strip_prefix("choco:") {
        if !platne_id(pkg) {
            return ne("Jméno balíčku Chocolatey není platné");
        }
        // Mimo složku Chocolatey je `choco:` jen odhad podle verze: stejně
        // starý PortableGit by odinstaloval Git z Program Files.
        let stejne = tool
            .installs
            .iter()
            .filter(|i| i.source == inst.source)
            .count();
        let jeho = pod(&p, &m.choco)
            || (stejne == 1
                && inst.version.is_some()
                && (inst.arp_stav.instalovana || inst.arp_stav.jmeno.is_some()));
        if !jeho {
            return ne(format!(
                "Nejde prokázat, že balíček Chocolatey „{pkg}“ je právě tahle instalace — odinstalovat by se mohla jiná"
            ));
        }
        let Some(e) = exe_nastroje(tools, "choco") else {
            return ne("Chocolatey se nenašlo");
        };
        return prikaz(vec![cesta(e), s("uninstall"), s(pkg), s("-y")], true);
    }
    if zdroj == "npm" {
        let Some(balik) = balik_npm(&tool.id) else {
            return ne("Neznámý balíček npm");
        };
        // `--prefix`: odebrat přesně odsud, i kdyby npm mělo nastavenou
        // jinou složku globálních balíčků.
        return match npm::pro_odinstalaci(tools, tool, inst) {
            Some(mut argv) => {
                argv.extend([
                    s("uninstall"),
                    s("-g"),
                    s(balik),
                    s("--prefix"),
                    cesta(inst.root.clone()),
                ]);
                prikaz(argv, false)
            }
            None => ne("Není tu funkční npm, kterým by šel balíček odebrat"),
        };
    }
    if tool.id == "node" && zdroj == "nvm" {
        let nvm = inst
            .root
            .parent()
            .map(|d| d.join("nvm.exe"))
            .filter(|p| p.is_file());
        let v = inst
            .root
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_prefix('v'))
            .filter(|v| cista_verze(v));
        return match (nvm, v) {
            (Some(n), Some(v)) => prikaz(vec![cesta(n), s("uninstall"), s(v)], false),
            _ => ne("nvm.exe se nenašlo"),
        };
    }
    if tool.id == "rust" && zdroj == "rustup" {
        let tc = Path::new(&inst.path)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .filter(|n| platne_id(n));
        return match (exe_nastroje(tools, "rustup"), tc) {
            (Some(e), Some(tc)) => {
                prikaz(vec![cesta(e), s("toolchain"), s("uninstall"), tc], false)
            }
            _ => ne("rustup se nenašel"),
        };
    }
    if tool.id == "rustup" {
        // I když ho zná winget: ten by jen pustil totéž, bez možnosti
        // odpovědět na dotaz rustupu.
        let Some(e) = inst.exe.clone() else {
            return ne("rustup.exe se nenašel");
        };
        return prikaz(vec![cesta(e), s("self"), s("uninstall")], false);
    }
    if je_v_scripts(&inst.path) {
        if !matches!(tool.id.as_str(), "cmake" | "ninja") {
            return ne("Neznámý balíček pipu");
        }
        let py = inst.root.join("python.exe");
        if !py.is_file() {
            return ne("Python, ke kterému balíček patří, se nenašel");
        }
        return prikaz(
            vec![
                cesta(py),
                s("-m"),
                s("pip"),
                s("uninstall"),
                tool.id.clone(),
            ],
            false,
        );
    }
    // Odinstalátor z registru míří na tuhle jednu instalaci; ID winget je
    // spárované jen podle verze. Proto má přednost.
    if let Some(a) = inst.arp_odinst.as_ref().filter(|_| zdroj.starts_with("winget:")) {
        return Ok(Cesta::Arp(a.clone()));
    }
    if let Some(id) = zdroj.strip_prefix("winget:") {
        let stejne = tool
            .installs
            .iter()
            .filter(|i| i.source == inst.source)
            .count();
        // Víc instalací pod jedním ID: winget by odebral jinou, nebo
        // skončil chybou.
        if stejne > 1 {
            return ne("winget má pod tímhle ID víc instalací a nejde mu říct, kterou odebrat — použij Nastavení → Aplikace");
        }
        if !platne_id(id) {
            return ne("ID balíčku winget není platné");
        }
        // Důkaz, že ID patří téhle instalaci: leží ve složce balíčku
        // winget, nebo se řádek winget jmenuje jako její položka v systému.
        let v_balicku = p.contains(&format!(r"\winget\packages\{}_", id.to_lowercase()));
        let podle_jmena = inst
            .winget_nazev
            .as_deref()
            .zip(inst.arp_stav.jmeno.as_deref())
            .is_some_and(|(w, a)| jmeno_winget_sedi(w, a));
        if !v_balicku && !podle_jmena {
            return ne(format!(
                "Nejde prokázat, že balíček winget {id} je právě tahle instalace — odinstalovat by se mohla jiná. Použij Nastavení → Aplikace"
            ));
        }
        let Some(w) = exe_nastroje(tools, "winget") else {
            return ne("winget se nenašel");
        };
        return prikaz(
            vec![
                cesta(w),
                s("uninstall"),
                s("--id"),
                s(id),
                s("-e"),
                s("--source"),
                s("winget"),
            ],
            true,
        );
    }
    if let Some(a) = &inst.arp_odinst {
        return Ok(Cesta::Arp(a.clone()));
    }
    // Leží pod položkou jiného programu (Qt, Android Studio), nebo jich
    // pod tou položkou je víc: do koše by šel kus fungující aplikace.
    if zdroj == "installer" {
        return match (&inst.arp_stav.jmeno, &inst.arp) {
            (Some(j), _) => ne(format!(
                "Odinstalátor „{j}“ WinSent spustit neumí — použij Nastavení → Aplikace"
            )),
            (None, Some((j, _))) => ne(format!("Patří programu „{j}“ — odebírá se s ním")),
            (None, None) => ne("Patří jinému programu — odebírá se s ním"),
        };
    }
    if zdroj == "standalone" {
        if let Some(j) = &inst.arp_stav.mimo {
            return ne(format!(
                "V systému je zapsaná jako „{j}“ — odinstaluj ji v Nastavení → Aplikace"
            ));
        }
        return do_kose(tools, tool, inst, m);
    }
    ne("WinSent nezná způsob, jak tuhle instalaci bezpečně odebrat")
}

fn do_kose(
    tools: &[DevTool],
    tool: &DevTool,
    inst: &DevInstall,
    m: &Mista,
) -> Result<Cesta, Ne> {
    let r = norm(&inst.root);
    let zdroj = inst.source.as_deref().unwrap_or("");
    if let Some(d) = cesty::chranena(&r, &tool.id, zdroj, m) {
        return ne(format!(
            "Nemá odinstalátor a složka {} {d}",
            inst.root.display()
        ));
    }
    // Uvnitř nesmí být jiný nástroj; co k tomuhle patří (npm v Node.js,
    // pip v Pythonu), odejde s ním a v okně je to vypsané.
    for t in tools {
        for i in &t.installs {
            let jina = t.id != tool.id || i.key != inst.key;
            let patri = PRISLUSNOST
                .iter()
                .any(|(d, p)| *d == t.id && *p == tool.id);
            if jina && !patri && (pod(&norm(&i.root), &r) || pod(&norm(Path::new(&i.path)), &r)) {
                return ne(format!("V její složce je i {} — WinSent ji nesmaže", t.name));
            }
        }
    }
    Ok(Cesta::Kos)
}

/// Koš u řádku: jde to, a když ne, proč. Levné — volá se při skládání
/// seznamu; úplné ověření dělá plán v okně a spuštění. U složky do koše
/// se podívá na disk (první úroveň), ať se nenabízí, co pak neprojde.
pub(super) fn info(tools: &[DevTool], tool: &DevTool, inst: &DevInstall, m: &Mista) -> OdinstInfo {
    let volba = zvol(tools, tool, inst, m).and_then(|c| {
        if c == Cesta::Kos {
            cesty::over_obsah(&inst.root, &tool.id).or_else(ne)?;
        }
        Ok(c)
    });
    match volba {
        Ok(c) => OdinstInfo {
            mozne: true,
            duvod: None,
            vs: false,
            kos: (c == Cesta::Kos).then(|| zobraz_cestu(&inst.root)),
        },
        Err(n) => OdinstInfo {
            mozne: false,
            duvod: Some(n.duvod),
            vs: n.vs,
            kos: None,
        },
    }
}

// ─────────────────────────── plán pro okno ───────────────────────────

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct OdkazNaInstalaci {
    pub nazev: String,
    pub hodnota: String,
    /// Uživatelská (HKCU) — jen tu jde odebrat; systémová se jen ukáže.
    pub uzivatel: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjektOdkaz {
    pub id: String,
    pub name: String,
    pub path: String,
}

/// Odpověď `devtool_uninstall_plan`: co se stane a koho se to dotkne.
#[derive(Debug, Clone, Serialize)]
pub struct PlanOdinstalace {
    pub nazev: String,
    pub verze: Option<String>,
    pub cesta: String,
    /// Jednou větou, co se stane.
    pub popis: String,
    /// Příkaz, nebo „do koše: <složka>“. UI ho při potvrzení pošle zpátky
    /// — spustí se jen totéž, co uživatel viděl.
    pub prikaz: String,
    pub kos: bool,
    /// Složka, která zmizí (jen když patří celá téhle instalaci).
    pub slozka: Option<String>,
    pub velikost: Option<u64>,
    /// Velikost je jen dolní odhad (složka je obří).
    pub velikost_neuplna: bool,
    pub path: Vec<OdkazNaInstalaci>,
    pub promenne: Vec<OdkazNaInstalaci>,
    pub zastupci: Vec<String>,
    pub zavisle: Vec<String>,
    /// None = projekty ještě nejsou načtené.
    pub projekty: Option<Vec<ProjektOdkaz>>,
    pub npmrc: Vec<String>,
    /// Co z té složky právě běží (odinstalaci to zastaví).
    pub procesy: Vec<String>,
    /// Ostatní instalace téhož nástroje, které zůstanou.
    pub zustane: Vec<String>,
    pub varovani: Vec<String>,
}

fn najdi<'a>(
    d: &'a DevToolsDto,
    tool: &str,
    klic: &str,
) -> Result<(&'a DevTool, &'a DevInstall), String> {
    let t = d
        .tools
        .iter()
        .find(|t| t.id == tool)
        .ok_or("Neznámý nástroj")?;
    let i = t
        .installs
        .iter()
        .find(|i| i.key == klic)
        .ok_or("Neznámá instalace — obnov seznam")?;
    Ok((t, i))
}

fn zobraz(c: &Cesta, tools: &[DevTool], inst: &DevInstall) -> String {
    match c {
        Cesta::Prikaz { argv, .. } => zobraz_kratce(tools, argv),
        Cesta::Arp(ArpOdinst { prikaz, .. }) => match prikaz {
            ArpPrikaz::Msi(g) => format!("MsiExec.exe /X{g}"),
            ArpPrikaz::Program { exe, args } => {
                let e = zobraz_prikaz(std::slice::from_ref(exe));
                format!("{e} {args}").trim_end().to_string()
            }
        },
        Cesta::Kos => format!("do koše: {}", inst.root.display()),
    }
}

/// Složka, která odinstalací zmizí celá. Sdílené (npm -g, shimy Scoopu
/// a Chocolatey, Scripts Pythonu, společný dotnet) ne — PATH do nich mířit
/// má dál. Odinstalátor výrobce bere složku své položky, i když nástroj
/// leží hlouběji: okno musí ukázat, co doopravdy zmizí.
fn vlastni_slozka(tool: &DevTool, inst: &DevInstall, c: &Cesta, m: &Mista) -> Option<PathBuf> {
    if *c == Cesta::Kos {
        return Some(inst.root.clone());
    }
    let zdroj = inst.source.as_deref().unwrap_or("");
    let r = norm(&inst.root);
    let sdilena = zdroj == "npm"
        || zdroj.starts_with("scoop")
        || tool.id == "dotnet"
        || je_v_scripts(&inst.path);
    let vyrobce = matches!(c, Cesta::Arp(_) | Cesta::Prikaz { instalator: true, .. });
    let koren = inst
        .arp_stav
        .misto
        .as_ref()
        .filter(|s| vyrobce && pod(&r, &norm(s)))
        .unwrap_or(&inst.root);
    let p = norm(Path::new(&inst.path));
    (!sdilena && !cesty::spolecna(&p, &norm(koren), m)).then(|| koren.clone())
}

/// Data, která odinstalátor smaže s programem a z názvu nástroje to
/// nikdo nečeká.
fn ztrata_dat(tool: &DevTool, inst: &DevInstall, c: &Cesta) -> Option<&'static str> {
    if !matches!(c, Cesta::Arp(_) | Cesta::Prikaz { instalator: true, .. }) {
        return None;
    }
    let msys = [inst.arp_stav.jmeno.as_deref(), inst.source.as_deref()]
        .into_iter()
        .flatten()
        .chain(match c {
            Cesta::Arp(a) => Some(a.nazev.as_str()),
            _ => None,
        })
        .any(|s| s.to_lowercase().contains("msys2"));
    if msys {
        return Some("Odinstaluje se celé prostředí MSYS2, ne jen GCC: všechny jeho balíčky i složka home s tvými soubory. Vrátit to nejde.");
    }
    (tool.id == "docker").then_some(
        "S Docker Desktopem zmizí i místní kontejnery, obrazy a svazky (volumes) s daty. Vrátit to nejde.",
    )
}

/// Nic z mazané složky nesmí běžet — odinstalátor by skončil chybou
/// nebo nechal půlku souborů na místě.
fn hlidat(tool: &DevTool, inst: &DevInstall, slozka: Option<&Path>) -> Option<straz::Hlidat> {
    Some(straz::Hlidat {
        koreny: vec![norm(slozka?)],
        jmena: &[],
        co: nazev_instalace(tool, inst),
        rada: "Zavři programy, které ho používají",
        blokuje: true,
    })
}

/// Jen čte. Složku do koše ověří na disku, ať se odmítnutí ukáže hned
/// v okně, ne až po potvrzení.
pub(super) fn plan(tool_id: &str, klic: &str) -> Result<PlanOdinstalace, String> {
    let d = dotaz(false);
    let (t, i) = najdi(&d, tool_id, klic)?;
    let m = Mista::nacti();
    let c = zvol(&d.tools, t, i, &m).map_err(|n| n.duvod)?;
    if c == Cesta::Kos {
        cesty::over_na_disku(&i.root)?;
        cesty::over_obsah(&i.root, &t.id)?;
    }
    let env = Prostredi::nacti();
    let slozka = vlastni_slozka(t, i, &c, &m);
    let r = slozka.as_deref().map(norm).unwrap_or_default();
    let mut varovani = Vec::new();

    let popis = match &c {
        Cesta::Prikaz { argv, .. } => {
            let kdo = Path::new(&argv[0])
                .file_stem()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            match kdo.as_str() {
                "winget" => "Odinstaluje ji winget. Odinstalátor se může zeptat na práva správce.",
                "scoop" => "Odinstaluje ji Scoop.",
                "choco" => "Odinstaluje ji Chocolatey (potřebuje práva správce).",
                "nvm" => "Verzi odebere nvm.",
                "rustup" if t.id == "rustup" => "rustup odinstaluje sám sebe a s ním všechny toolchainy, Cargo i programy z cargo install.",
                "rustup" => "Toolchain odebere rustup.",
                "python" => "Balíček odebere pip svého Pythonu.",
                _ => "Balíček odebere npm.",
            }
            .to_string()
        }
        Cesta::Arp(a) => format!(
            "Spustí se odinstalátor výrobce „{}“ z Aplikací a funkcí. Může se zeptat na práva správce.",
            a.nazev
        ),
        Cesta::Kos => "Odinstalátor nemá a nikdo ji nespravuje — celá její složka se přesune do koše, odkud jde obnovit.".into(),
    };
    let pta_se = t.id == "rustup"
        || matches!(&c, Cesta::Prikaz { argv, .. } if argv.iter().any(|a| a == "pip"));
    if pta_se {
        varovani.push(
            "Příkaz se v konzoli zeptá, jestli pokračovat — odpověz tam y a Enter.".to_string(),
        );
    }
    varovani.extend(ztrata_dat(t, i, &c).map(str::to_string));
    if i.nvm_symlink {
        varovani.push("NVM_SYMLINK ukazuje na tuhle složku: proměnná patří nvm, proto zůstane, a nvm use tu složku založí znovu jako odkaz.".into());
    }

    // PATH a proměnné mířící dovnitř. Registr se čte nerozbalený, ať je
    // vidět přesně to, co v něm je.
    let sys = registry::enum_values(HKEY_LOCAL_MACHINE, KLIC_SYS_ENV);
    let usr = registry::enum_values(HKEY_CURRENT_USER, "Environment");
    let (path, promenne) = odkazy(&sys, &usr, &r, &|n| env.prom(n));

    let (velikost, velikost_neuplna) = match &slozka {
        Some(s) => {
            let (b, _, strop) = knihovny::velikost_slozky(s, Duration::from_secs(3), 200_000);
            (Some(b), strop)
        }
        None => (None, false),
    };
    if c == Cesta::Kos {
        cesty::kos_prijme(&i.root, velikost)?;
    }
    // rustup se odinstalovává sám — jeho proces z té složky běžet musí,
    // ale teprve po kontrole; cizí (cargo, rust-analyzer) vadí.
    let procesy = hlidat(t, i, slozka.as_deref())
        .map(|h| {
            straz::zamykajici(&h, &straz::bezici())
                .iter()
                .map(|(jm, pid, _)| format!("{jm} (PID {pid})"))
                .collect()
        })
        .unwrap_or_default();
    Ok(PlanOdinstalace {
        nazev: t.name.clone(),
        verze: i.version.clone(),
        cesta: i.path.clone(),
        popis,
        prikaz: zobraz(&c, &d.tools, i),
        kos: c == Cesta::Kos,
        velikost,
        velikost_neuplna,
        path,
        promenne,
        zastupci: if r.is_empty() {
            Vec::new()
        } else {
            zastupci(&env, &r)
        },
        zavisle: zavisle(&d.tools, t, i, &env),
        projekty: projekty::pouzivajici(&t.id).map(|v| {
            v.into_iter()
                .map(|(id, name, path)| ProjektOdkaz { id, name, path })
                .collect()
        }),
        npmrc: npm::npmrc_miri(&env, &r),
        procesy,
        zustane: t
            .installs
            .iter()
            .filter(|x| x.key != i.key)
            .map(|x| format!("{} ({})", x.version.as_deref().unwrap_or("?"), x.path))
            .collect(),
        varovani,
        slozka: slozka.map(|s| zobraz_cestu(&s)),
    })
}

/// Položky PATH a proměnné, které míří do složky `r` (normalizované).
fn odkazy(
    sys: &[(String, String)],
    usr: &[(String, String)],
    r: &str,
    hledej: &dyn Fn(&str) -> Option<String>,
) -> (Vec<OdkazNaInstalaci>, Vec<OdkazNaInstalaci>) {
    let (mut path, mut promenne) = (Vec::new(), Vec::new());
    if r.is_empty() {
        return (path, promenne);
    }
    for (seznam, uzivatel) in [(sys, false), (usr, true)] {
        for (n, v) in seznam {
            // Proměnná = „PATH o jedné položce“: stejné pravidlo, co do
            // složky míří, jako má samotný úklid.
            let miri = cesty::path_bez(v, r, hledej).1;
            if n.eq_ignore_ascii_case("path") {
                path.extend(miri.into_iter().map(|hodnota| OdkazNaInstalaci {
                    nazev: "PATH".into(),
                    hodnota,
                    uzivatel,
                }));
            } else if !miri.is_empty() && !cesty::nesmi_pryc(n) {
                promenne.push(OdkazNaInstalaci {
                    nazev: n.clone(),
                    hodnota: v.clone(),
                    // Seznam víc cest se sám neodebírá, jen ukáže.
                    uzivatel: uzivatel && !v.contains(';'),
                });
            }
        }
    }
    (path, promenne)
}

/// Zástupci v nabídce Start, kteří míří do složky.
fn zastupci(env: &Prostredi, r: &str) -> Vec<String> {
    let mut fronta: Vec<PathBuf> = [&env.programdata, &env.appdata]
        .iter()
        .map(|p| p.join(r"Microsoft\Windows\Start Menu\Programs"))
        .collect();
    let r = r.to_string();
    // Vlastní vlákno: čtení zástupců chce COM.
    std::thread::spawn(move || {
        win_sys::wic::init_com_for_thread();
        let mut out = Vec::new();
        let mut precteno = 0;
        while let Some(d) = fronta.pop() {
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let p = e.path();
                if e.file_type().is_ok_and(|t| t.is_dir()) {
                    fronta.push(p);
                } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
                    precteno += 1;
                    if precteno > 2000 {
                        return out;
                    }
                    let cil = win_sys::shortcut::resolve_lnk(&p.to_string_lossy());
                    if cil.is_some_and(|c| pod(&norm(Path::new(&c)), &r)) {
                        out.push(zobraz_cestu(&p));
                    }
                }
            }
        }
        out.sort();
        out
    })
    .join()
    .unwrap_or_default()
}

/// Co na instalaci stojí: nástroje uvnitř a co přes ni běží.
fn zavisle(tools: &[DevTool], tool: &DevTool, inst: &DevInstall, env: &Prostredi) -> Vec<String> {
    let r = norm(&inst.root);
    let mut out = Vec::new();
    for t in tools {
        for i in &t.installs {
            if t.id == tool.id && i.key == inst.key {
                continue;
            }
            let zdroj = i.source.as_deref().unwrap_or("");
            // Složka globálních balíčků npm drží i cizí nástroje, ale ty
            // odebráním jednoho balíčku nezmizí.
            let uvnitr = pod(&norm(&i.root), &r) && inst.source.as_deref() != Some("npm");
            let patri = match tool.id.as_str() {
                "rustup" => matches!(t.id.as_str(), "rust" | "cargo") && zdroj == "rustup",
                "rust" => t.id == "cargo" && inst.active && zdroj == "rustup",
                // Node.js z terminálu spouští i nástroje z npm -g.
                "node" => inst.active && zdroj == "npm",
                _ => false,
            };
            if uvnitr || patri {
                out.push(nazev_instalace(t, i));
            }
        }
    }
    if tool.id == "node" {
        let prefix = npm::prefix(env, &inst.root)
            .map(|(p, _)| p)
            .filter(|_| inst.active)
            .unwrap_or_else(|| inst.root.clone());
        let b = npm::globalni(&prefix);
        if !b.is_empty() {
            out.push(format!("Globální balíčky npm: {}", vycet(&b)));
        }
    }
    if tool.id == "rustup" {
        let p: Vec<String> = std::fs::read_to_string(env.cargo_home().join(".crates2.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| {
                Some(
                    v.get("installs")?
                        .as_object()?
                        .keys()
                        .filter_map(|k| k.split(' ').next().map(str::to_string))
                        .collect(),
                )
            })
            .unwrap_or_default();
        if !p.is_empty() {
            out.push(format!("Programy z cargo install: {}", vycet(&p)));
        }
    }
    out.dedup();
    out
}

fn vycet(v: &[String]) -> String {
    let mut s = v.iter().take(12).cloned().collect::<Vec<_>>().join(", ");
    if v.len() > 12 {
        s.push_str(&format!(" a dalších {}", v.len() - 12));
    }
    s
}

// ─────────────────────────────── spuštění ───────────────────────────────

/// Kroky odinstalace; zobrazený příkaz musí sedět s tím, co uživatel
/// v okně potvrdil.
fn plan_spusteni(
    tool_id: &str,
    klic: &str,
    videny: &str,
    uklid_path: bool,
    uklid_promennych: bool,
    okno: Option<isize>,
) -> Result<Plan, String> {
    let d = dotaz(false);
    let (t, i) = najdi(&d, tool_id, klic)?;
    let m = Mista::nacti();
    let c = zvol(&d.tools, t, i, &m).map_err(|n| n.duvod)?;
    let display = zobraz(&c, &d.tools, i);
    if display != videny {
        return Err("Instalace se mezitím změnila — otevři okno znovu.".into());
    }
    let slozka = vlastni_slozka(t, i, &c, &m);
    let nazev = nazev_instalace(t, i);
    let profil = Some(zobraz_cestu(&proc_env("USERPROFILE")));
    let mut prvni = match &c {
        Cesta::Prikaz { argv, instalator } => {
            // `python -m` bere pracovní složku do sys.path (viz sestav_prikaz).
            let cwd = if argv.iter().any(|a| a == "-m") {
                Some(zobraz_cestu(&proc_env("SystemRoot").join("System32")))
            } else {
                profil
            };
            let mut k = Krok::program(nazev.clone(), display.clone(), argv, cwd);
            k.instalator = *instalator;
            k
        }
        Cesta::Arp(a) => {
            let (exe, args, cwd) = match &a.prikaz {
                ArpPrikaz::Msi(g) => (
                    proc_env("SystemRoot").join(r"System32\msiexec.exe"),
                    format!("/X{g}"),
                    profil,
                ),
                ArpPrikaz::Program { exe, args } => {
                    let e = PathBuf::from(exe);
                    if !e.is_file() {
                        return Err(format!("Odinstalátor {exe} na disku není"));
                    }
                    // Některé odinstalátory hledají svá data vedle sebe.
                    let dir = e.parent().map(zobraz_cestu);
                    (e, args.clone(), dir)
                }
            };
            let mut k = Krok::program(nazev.clone(), display.clone(), &[], cwd);
            k.akce = Akce::Program {
                exe,
                args: Argumenty::Surove(args),
            };
            k.rodina = Rodina::Instalator;
            k.instalator = true;
            k
        }
        Cesta::Kos => {
            let (s, id) = (i.root.clone(), t.id.clone());
            let mut k = Krok::vnitrni(&nazev, false, move |hlas, _| {
                hlas.sys(cesty::do_kose(&s, &id, okno)?);
                Ok(())
            });
            k.prikaz = display.clone();
            k
        }
    };
    prvni.hlidat = hlidat(t, i, slozka.as_deref());
    let mut kroky = vec![prvni];

    // Odinstalátor umí skončit nulou, i když ho uživatel zavřel křížkem.
    // Rozhoduje, jestli instalace z disku opravdu zmizela.
    let co = PathBuf::from(&i.path);
    kroky.push(Krok::vnitrni("ověření", true, move |hlas, zastavit| {
        let t = Instant::now();
        while co.exists() && t.elapsed() < Duration::from_secs(8) {
            if zastavit.load(AtomOrd::Relaxed) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        if co.exists() {
            return Err(format!(
                "{} pořád existuje — odinstalace neproběhla, nebo se dokončí až po restartu.",
                co.display()
            ));
        }
        hlas.sys("Ověřeno: instalace z disku zmizela.");
        Ok(())
    }));
    if let Some(s) = slozka.filter(|_| uklid_path || uklid_promennych) {
        kroky.push(Krok::vnitrni("úklid proměnných", true, move |hlas, _| {
            cesty::uklid_uzivatele(&s, uklid_path, uklid_promennych, &mut |r| hlas.sys(r))
        }));
    }
    Ok(Plan {
        kroky,
        ohlasit: true,
        popis: historie::Popis {
            druh: "uninstall",
            nazev,
            misto: Some(i.path.clone()),
            prikazy: vec![display],
        },
        nastroje: souvisejici(&d.tools, std::slice::from_ref(&t.id)),
        preskoceno: Vec::new(),
    })
}

/// Co odinstalace udělá a koho se dotkne. Jen čte.
#[tauri::command]
pub async fn devtool_uninstall_plan(
    tool_id: String,
    install_key: String,
) -> Result<PlanOdinstalace, String> {
    crate::v_poolu(move || plan(&tool_id, &install_key)).await?
}

/// Spustí odinstalaci potvrzenou v okně. `prikaz` = co okno ukázalo;
/// jen se porovná, nikdy nespouští.
#[tauri::command]
pub async fn devtool_uninstall_run(
    window: tauri::WebviewWindow,
    tool_id: String,
    install_key: String,
    prikaz: String,
    uklid_path: bool,
    uklid_promennych: bool,
) -> Result<u32, String> {
    use tauri::Manager;
    let okno = window.hwnd().ok().map(|h| h.0 as isize);
    let app = window.app_handle().clone();
    crate::v_poolu(move || {
        let p = plan_spusteni(
            &tool_id,
            &install_key,
            &prikaz,
            uklid_path,
            uklid_promennych,
            okno,
        )?;
        beh::spust_plan(p, odesilatel(app))
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::super::tests::{inst, kontext_testovy, nastroj, vzorove_nastroje};
    use super::*;

    const GUID: &str = "{3B8900EE-7FD0-478F-B473-273420E55146}";

    #[test]
    fn uninstall_string_se_rozebere_bez_shellu() {
        let r = |t: &str| rozeber(t, false, "x");
        assert_eq!(
            r(r#""C:\Program Files\Git\unins001.exe" /SILENT"#),
            Ok(ArpPrikaz::Program {
                exe: r"C:\Program Files\Git\unins001.exe".into(),
                args: "/SILENT".into()
            })
        );
        // Bez uvozovek a s mezerou v cestě.
        assert_eq!(
            r(r"C:\Program Files\LLVM\Uninstall.exe"),
            Ok(ArpPrikaz::Program {
                exe: r"C:\Program Files\LLVM\Uninstall.exe".into(),
                args: String::new()
            })
        );
        // MSI: /I (změnit) se změní na odebrání, vlastnosti navíc se zahodí.
        for t in [
            format!("MsiExec.exe /I{GUID}"),
            format!("MsiExec.exe /X{GUID}"),
            format!(r"C:\Windows\System32\msiexec.exe /x {GUID} TRANSFORMS=\\zlo\x.mst"),
        ] {
            assert_eq!(r(&t), Ok(ArpPrikaz::Msi(GUID.into())), "{t}");
        }
        assert_eq!(
            rozeber("cokoli", true, GUID),
            Ok(ArpPrikaz::Msi(GUID.into()))
        );
        for t in [
            "MsiExec.exe /X{neni-guid}",
            "MsiExec.exe /X",
            r"MsiExec.exe /i C:\zlo.msi",
            &format!(r"MsiExec.exe /i C:\zlo.msi {GUID}"),
            r#"powershell -c "& 'C:\Users\X\.bun\uninstall.ps1'""#,
            r"powershell.exe -c x",
            r#""C:\Windows\System32\cmd.exe" /c rd /s /q C:\"#,
            r#"rundll32.exe x.dll,Uninstall"#,
            "unins000.exe /S",
            r"\\server\x\unins000.exe",
            r"C:\x\..\Windows\unins000.exe",
            r"%TEMP%\unins000.exe",
            "C:\\x\\unins000.exe\n/S",
            "",
        ] {
            assert!(r(t).is_err(), "{t:?}");
        }
    }

    fn arp(nazev: &str, verze: &str, misto: &str, un: &str) -> Arp {
        Arp {
            nazev: nazev.into(),
            verze: Some(verze.into()),
            misto: norm(Path::new(misto)),
            misto_puvodni: misto.into(),
            zamek: None,
            produkt: "x".into(),
            uninstall: Some(un.into()),
            system: false,
            msi: false,
        }
    }

    #[test]
    fn odinstalator_jen_pro_tuhle_instalaci() {
        let nalez = |t: &'static str, p: PathBuf, v: &str| {
            let mut n = Nalez::novy(t, Some(p.clone()), p.clone(), koren(&p));
            n.verze = Some(v.into());
            n
        };
        let un = r#""C:\x\un.exe""#;
        let mut ctx = kontext_testovy();
        ctx.arp = vec![
            arp("Git", "2.34.1", r"C:\Program Files\Git", un),
            arp(
                "Android Studio",
                "2024.1",
                r"C:\Program Files\Android\Android Studio",
                un,
            ),
            arp("Java SE", "17", r"D:\Javy", un),
            arp("Node.js", "21.0.0", "", &format!("MsiExec.exe /I{GUID}")),
            arp("Bun", "1.1", r"C:\Users\X\.bun", "powershell -c x"),
        ];
        let pro = |n: &Nalez, m: &[&Nalez]| arp_pro(n, m, &ctx);
        let git = nalez(
            "git",
            r"C:\Program Files\Git\cmd\git.exe".into(),
            "2.34.1",
        );
        assert_eq!(pro(&git, &[&git]).unwrap().nazev, "Git");
        // Java přibalená v cizím programu: odinstalovat se nesmí on.
        let jbr = nalez(
            "java",
            r"C:\Program Files\Android\Android Studio\jbr\bin\java.exe".into(),
            "17.0.1",
        );
        assert_eq!(pro(&jbr, &[&jbr]), None);
        // Dvě Javy pod jednou položkou: nejde říct, která by zmizela.
        let a = nalez("java", r"D:\Javy\a\bin\java.exe".into(), "17.0.1");
        let b = nalez("java", r"D:\Javy\b\bin\java.exe".into(), "17.0.2");
        assert_eq!(pro(&a, &[&a, &b]), None);
        // MSI Node.js složku nezapisuje → podle verze; nvm se stejnou
        // verzí ho nezmate a sám ho nedostane.
        let msi = nalez(
            "node",
            proc_env("ProgramFiles").join(r"nodejs\node.exe"),
            "21.0.0",
        );
        let nvm = nalez("node", r"C:\nvm\v21.0.0\node.exe".into(), "21.0.0");
        assert_eq!(
            pro(&msi, &[&msi, &nvm]).unwrap().prikaz,
            ArpPrikaz::Msi(GUID.into())
        );
        assert_eq!(pro(&nvm, &[&msi, &nvm]), None);
        // Node.js z MSI ve vlastní složce: do koše ne, v systému by zůstal
        // zapsaný. Přenosná kopie vedle řádně nainstalovaného ano.
        let stav = |n: &Nalez, m: &[&Nalez]| arp_stav(n, m, &ctx);
        let vlastni = nalez("node", r"D:\nodejs\node.exe".into(), "21.0.0");
        assert_eq!(stav(&vlastni, &[&vlastni]).mimo.as_deref(), Some("Node.js"));
        assert_eq!(stav(&vlastni, &[&vlastni, &msi]).mimo, None);
        let jina = nalez("node", r"D:\nodejs\node.exe".into(), "20.1.0");
        assert_eq!(stav(&jina, &[&jina]).mimo, None);
        let g = stav(&git, &[&git]);
        assert_eq!(g.jmeno.as_deref(), Some("Git"));
        assert_eq!(g.misto, Some(PathBuf::from(r"C:\Program Files\Git")));
        // Cizí položka se jako vlastní nebere.
        assert_eq!(stav(&jbr, &[&jbr]).jmeno, None);
        // Zamčená položka: důvod ano, odinstalátor ne.
        let mut zam = kontext_testovy();
        let mut a = arp("Git", "2.34.1", r"C:\Program Files\Git", un);
        a.zamek = zamek_arp("Git", true, None, None);
        zam.arp = vec![a];
        assert_eq!(arp_pro(&git, &[&git], &zam), None);
        assert!(arp_stav(&git, &[&git], &zam).zamek.unwrap().contains("NoRemove"));
        assert!(zamek_arp("X", false, Some("Y"), None).unwrap().contains("aktualizace"));
        assert!(zamek_arp("X", false, None, Some("Hotfix")).is_some());
        assert_eq!(zamek_arp("X", false, Some(""), Some("")), None);
        // Skript jako odinstalátor: žádný.
        let bun = nalez("bun", r"C:\Users\X\.bun\bin\bun.exe".into(), "1.1");
        assert_eq!(pro(&bun, &[&bun]), None);
        assert!(!jmeno_sedi("git", "Gitea") && !jmeno_sedi("java", "JavaScript tools"));
        assert!(jmeno_sedi("java", "Java 8 Update 513 (64-bit)"));
        assert!(jmeno_sedi("python", "Python 3.12.1 (64-bit)"));
    }

    #[test]
    fn prikazy_odinstalace_z_povoleneho_seznamu() {
        let mut tools = vzorove_nastroje();
        tools.push(nastroj(
            "rust",
            vec![inst(
                "rs",
                r"C:\Users\X\.rustup\toolchains\stable-x86_64-pc-windows-msvc",
                Some("rustup"),
                Some("1.90.0"),
            )],
        ));
        let mut bun = inst(
            "bn",
            r"D:\bun\bin\bun.exe",
            Some("standalone"),
            Some("1.1.0"),
        );
        // Kořen jako ze skenu (D:\bun, ne D:\bun\bin).
        bun.root = PathBuf::from(r"D:\bun");
        tools.push(nastroj("bun", vec![bun]));
        tools.push(nastroj(
            "msvc",
            vec![inst(
                "vs",
                r"C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\x.exe",
                Some("winget:Microsoft.VisualStudio.2022.BuildTools"),
                None,
            )],
        ));
        let m = Mista {
            systemroot: r"c:\windows".into(),
            programfiles: vec![
                r"c:\program files".into(),
                r"c:\program files (x86)".into(),
            ],
            programdata: r"c:\programdata".into(),
            profil: r"c:\users\x".into(),
            appdata: r"c:\users\x\appdata\roaming".into(),
            localappdata: r"c:\users\x\appdata\local".into(),
            scoop: vec![r"c:\users\x\scoop".into(), r"e:\scoop-vse".into()],
            choco: r"c:\programdata\chocolatey".into(),
            vlastni: r"c:\winsent".into(),
        };
        // Bez důkazu, že ID patří téhle instalaci, winget nesmí nic.
        let (duvod, _) = {
            let t = tools.iter().find(|t| t.id == "git").unwrap();
            zvol(&tools, t, &t.installs[0], &m).map_err(|n| (n.duvod, n.vs)).unwrap_err()
        };
        assert!(duvod.contains("Nejde prokázat"), "{duvod}");
        {
            let g = tools.iter_mut().find(|t| t.id == "git").unwrap();
            g.installs[0].arp_stav.jmeno = Some("Git".into());
            g.installs[0].winget_nazev = Some("Git".into());
        }
        let z = |tools: &[DevTool], tid: &str, key: &str| {
            let t = tools.iter().find(|t| t.id == tid).unwrap();
            let i = t.installs.iter().find(|i| i.key == key).unwrap();
            zvol(tools, t, i, &m).map_err(|n| (n.duvod, n.vs))
        };
        let argv = |tid: &str, key: &str| match z(&tools, tid, key) {
            Ok(Cesta::Prikaz { argv, .. }) => argv,
            x => panic!("{tid}/{key}: {x:?}"),
        };
        assert_eq!(
            argv("git", "g1")[1..],
            ["uninstall", "--id", "Git.Git", "-e", "--source", "winget"]
        );
        assert_eq!(
            argv("rust", "rs")[1..],
            ["toolchain", "uninstall", "stable-x86_64-pc-windows-msvc"]
        );
        assert_eq!(argv("rustup", "r")[1..], ["self", "uninstall"]);
        // Podvržená ID.
        for k in ["g3", "g4", "g5"] {
            assert!(z(&tools, "git", k).is_err(), "{k}");
        }
        // Samostatná složka do koše; systém, Store a správci ne.
        assert_eq!(z(&tools, "bun", "bn"), Ok(Cesta::Kos));
        assert!(z(&tools, "msvc", "vs").unwrap_err().1, "VS → Installer");
        for (t, k) in [("winget", "w"), ("scoop", "s"), ("choco", "c"), ("pip", "p")] {
            assert!(z(&tools, t, k).is_err(), "{t}");
        }
        let s_kořenem = |cesta: &str| {
            let mut t2 = tools.clone();
            let g = t2.iter_mut().find(|t| t.id == "git").unwrap();
            g.installs[1].root = PathBuf::from(cesta);
            z(&t2, "git", "g2")
        };
        assert_eq!(s_kořenem(r"C:\Tools\Git"), Ok(Cesta::Kos));
        assert!(s_kořenem(r"C:\Tools").is_err());
        assert!(s_kořenem(r"C:\Program Files\Git").is_err());
        assert!(s_kořenem(r"C:\Windows\Git").is_err());
        assert!(s_kořenem(r"C:\Users\X").is_err());
        // Cizí nástroj uvnitř mazané složky.
        let mut t3 = tools.clone();
        t3.push(nastroj(
            "deno",
            vec![inst(
                "dd",
                r"D:\bun\deno\deno.exe",
                Some("standalone"),
                None,
            )],
        ));
        assert!(z(&t3, "bun", "bn").unwrap_err().0.contains("deno"));
        // Dvě instalace pod jedním ID winget: jen přes odinstalátor výrobce.
        let mut t4 = tools.clone();
        let a = ArpOdinst {
            nazev: "Git".into(),
            prikaz: ArpPrikaz::Msi(GUID.into()),
        };
        let g = t4.iter_mut().find(|t| t.id == "git").unwrap();
        g.installs[1].source = Some("winget:Git.Git".into());
        g.installs[1].arp_odinst = Some(a.clone());
        assert!(z(&t4, "git", "g1").is_err());
        assert_eq!(z(&t4, "git", "g2"), Ok(Cesta::Arp(a)));
        // I jediná instalace s tím ID: odinstalátor z registru má přednost.
        let mut t5 = tools.clone();
        let g = t5.iter_mut().find(|t| t.id == "git").unwrap();
        g.installs[0].arp_odinst = g.installs[0].arp_stav.jmeno.clone().map(|nazev| ArpOdinst {
            nazev,
            prikaz: ArpPrikaz::Msi(GUID.into()),
        });
        assert!(matches!(z(&t5, "git", "g1"), Ok(Cesta::Arp(_))));
        // Zamčená položka neprojde ani přes winget.
        g_zamek(&mut t5);
        assert!(z(&t5, "git", "g1").unwrap_err().0.contains("NoRemove"));
        // Cizí program (Qt): ne do koše, ale říct čí je.
        let mut t6 = tools.clone();
        let b = &mut t6.iter_mut().find(|t| t.id == "bun").unwrap().installs[0];
        b.source = Some("installer".into());
        b.arp = Some(("Qt".into(), None));
        assert!(z(&t6, "bun", "bn").unwrap_err().0.contains("Patří programu „Qt“"));
        // Zapsaná v systému, jen v nezvyklé složce.
        let b = &mut t6.iter_mut().find(|t| t.id == "bun").unwrap().installs[0];
        b.source = Some("standalone".into());
        b.arp_stav.mimo = Some("Bun 1.1".into());
        assert!(z(&t6, "bun", "bn").unwrap_err().0.contains("Nastavení"));
        // Součást Windows.
        let w = nastroj(
            "wsl",
            vec![inst(
                "l",
                r"C:\Windows\System32\wsl.exe",
                Some("Windows"),
                None,
            )],
        );
        assert!(zvol(&tools, &w, &w.installs[0], &m).is_err());
    }

    fn g_zamek(tools: &mut [DevTool]) {
        let g = tools.iter_mut().find(|t| t.id == "git").unwrap();
        g.installs[0].arp_stav.zamek = zamek_arp("Git", true, None, None);
    }

    fn mista() -> Mista {
        Mista {
            systemroot: r"c:\windows".into(),
            programfiles: vec![r"c:\program files".into()],
            programdata: r"c:\programdata".into(),
            profil: r"c:\users\x".into(),
            scoop: vec![r"c:\users\x\scoop".into(), r"e:\scoop-vse".into()],
            choco: r"c:\programdata\chocolatey".into(),
            ..Default::default()
        }
    }

    /// Dvě JDK stejné verze od různých výrobců: řádek Oracle dostane ta
    /// první v seznamu (Microsoft). Odinstalovat přes něj se nesmí nic.
    #[test]
    fn winget_id_podle_verze_neni_dukaz() {
        let mut tools = vzorove_nastroje();
        tools.retain(|t| t.id == "winget");
        let mut ms = inst("ms", r"C:\Program Files\Microsoft\jdk-21.0.2\bin\java.exe", Some("installer"), Some("21.0.2"));
        ms.arp_stav.jmeno = Some("Microsoft Build of OpenJDK with Hotspot 21.0.2 (x64)".into());
        let mut or = inst("or", r"C:\Program Files\Java\jdk-21\bin\java.exe", Some("installer"), Some("21.0.2"));
        or.arp_stav.jmeno = Some("Java(TM) SE Development Kit 21.0.2 (64-bit)".into());
        tools.push(nastroj("java", vec![ms, or]));
        // Přenosný node.exe první na PATH vedle MSI téže verze.
        tools.push(nastroj(
            "node",
            vec![inst("zip", r"D:\node-v20.10.0\node.exe", Some("standalone"), Some("20.10.0"))],
        ));
        let radek = |nazev: &str, id: &str, verze: &str| WingetRadek {
            nazev: nazev.into(),
            id: id.into(),
            verze: verze.into(),
            dostupna: None,
            zdroj: Some("winget".into()),
        };
        let radky = [
            radek("Java(TM) SE Development Kit 21.0.2 (64-bit)", "Oracle.JDK.21", "21.0.2"),
            radek("Node.js", "OpenJS.NodeJS.LTS", "20.10.0"),
        ];
        let sparovano = sparuj_winget(&tools, &radky);
        for ((t, k), r) in &sparovano {
            let i = tools.iter_mut().find(|x| &x.id == t).unwrap();
            let i = i.installs.iter_mut().find(|i| &i.key == k).unwrap();
            i.source = Some(format!("winget:{}", r.id));
            i.winget_nazev = Some(r.nazev.clone());
        }
        let m = mista();
        let z = |tid: &str, n: usize| {
            let t = tools.iter().find(|t| t.id == tid).unwrap();
            zvol(&tools, t, &t.installs[n], &m)
        };
        assert_eq!(tools[1].installs[0].source.as_deref(), Some("winget:Oracle.JDK.21"));
        assert!(z("java", 0).unwrap_err().duvod.contains("Nejde prokázat"));
        assert!(z("node", 0).unwrap_err().duvod.contains("Nejde prokázat"));
        // Přenosný balíček winget dokazuje jeho složka.
        let t = nastroj(
            "ninja",
            vec![inst(
                "j",
                r"C:\Users\X\AppData\Local\Microsoft\WinGet\Packages\Ninja-build.Ninja_Microsoft.Winget.Source_8wekyb3d8bbwe\ninja.exe",
                Some("winget:Ninja-build.Ninja"),
                Some("1.12.0"),
            )],
        );
        assert!(matches!(zvol(&tools, &t, &t.installs[0], &m), Ok(Cesta::Prikaz { .. })));
    }

    #[test]
    fn choco_jen_prokazana_instalace() {
        let m = mista();
        let mut tools = vzorove_nastroje();
        tools.retain(|t| matches!(t.id.as_str(), "choco" | "scoop"));
        let choco = |k: &str, p: &str, balik: &str, instalovana| {
            let mut i = inst(k, p, Some(balik), Some("2.45.1"));
            i.root = koren(Path::new(p));
            i.arp_stav.instalovana = instalovana;
            i
        };
        let pf = choco("a", r"C:\Program Files\Git\cmd\git.exe", "choco:git", true);
        let portable = choco("b", r"D:\PortableGit\cmd\git.exe", "choco:git", false);
        let obe = nastroj("git", vec![pf.clone(), portable.clone()]);
        assert!(zvol(&tools, &obe, &obe.installs[0], &m).is_err());
        assert!(zvol(&tools, &obe, &obe.installs[1], &m).is_err());
        let sam = nastroj("git", vec![portable]);
        assert!(zvol(&tools, &sam, &sam.installs[0], &m).is_err());
        let sam = nastroj("git", vec![pf]);
        assert!(matches!(zvol(&tools, &sam, &sam.installs[0], &m), Ok(Cesta::Prikaz { .. })));

        // Shim: kořen je celé Chocolatey — to odinstalací ninja nezmizí.
        let shim = nastroj(
            "ninja",
            vec![choco("n", r"C:\ProgramData\chocolatey\bin\ninja.exe", "choco:ninja", false)],
        );
        let i = &shim.installs[0];
        assert_eq!(i.root, PathBuf::from(r"C:\ProgramData\chocolatey"));
        let c = zvol(&tools, &shim, i, &m).unwrap();
        assert_eq!(vlastni_slozka(&shim, i, &c, &m), None);

        // Společný Scoop (SCOOP_GLOBAL) chce -g, uživatelský ne.
        for (p, g) in [
            (r"E:\scoop-vse\apps\git\current\cmd\git.exe", true),
            (r"C:\Users\X\scoop\apps\git\current\cmd\git.exe", false),
        ] {
            let t = nastroj("git", vec![inst("s", p, Some("scoop:git"), Some("2.45.1"))]);
            let Ok(Cesta::Prikaz { argv, .. }) = zvol(&tools, &t, &t.installs[0], &m) else {
                panic!("{p}");
            };
            assert_eq!(argv.iter().any(|a| a == "-g"), g, "{p}");
        }
    }

    /// Okno ukáže složku, kterou odinstalátor opravdu smaže, a upozorní
    /// na data, o která se přijde.
    #[test]
    fn rozsah_odinstalatoru_vyrobce() {
        let m = mista();
        let mut i = inst("g", r"C:\msys64\ucrt64\bin\gcc.exe", Some("installer"), Some("13.2"));
        i.root = r"C:\msys64\ucrt64".into();
        i.arp_stav.misto = Some(r"C:\msys64".into());
        let t = nastroj("mingw", vec![i]);
        let c = Cesta::Arp(ArpOdinst {
            nazev: "MSYS2".into(),
            prikaz: ArpPrikaz::Msi(GUID.into()),
        });
        let i = &t.installs[0];
        assert_eq!(vlastni_slozka(&t, i, &c, &m), Some(PathBuf::from(r"C:\msys64")));
        assert!(ztrata_dat(&t, i, &c).unwrap().contains("home"));
        assert_eq!(ztrata_dat(&t, i, &Cesta::Kos), None);
        let d = nastroj("docker", vec![inst("d", r"C:\Program Files\Docker\x.exe", None, None)]);
        let c = Cesta::Arp(ArpOdinst {
            nazev: "Docker Desktop".into(),
            prikaz: ArpPrikaz::Msi(GUID.into()),
        });
        assert!(ztrata_dat(&d, &d.installs[0], &c).unwrap().contains("kontejnery"));
    }

    #[test]
    fn odkazy_na_instalaci() {
        let s = |v: &[(&str, &str)]| {
            v.iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect::<Vec<_>>()
        };
        let sys = s(&[
            ("Path", r"C:\Windows;C:\jdk-21\bin"),
            ("JAVA_HOME", r"C:\jdk-21"),
        ]);
        let usr = s(&[
            ("Path", r"C:\x;C:\jdk-21\bin\"),
            ("JDK_HOME", r"C:\jdk-21\"),
            ("TEMP", r"C:\jdk-21\tmp"),
            ("CLASSPATH", r"C:\jdk-21\lib;C:\y"),
            ("JINA", r"C:\jdk-210"),
        ]);
        let (p, v) = odkazy(&sys, &usr, r"c:\jdk-21", &|_| None);
        assert_eq!(
            p.iter().map(|o| o.uzivatel).collect::<Vec<_>>(),
            [false, true]
        );
        let jm: Vec<(&str, bool)> = v.iter().map(|o| (o.nazev.as_str(), o.uzivatel)).collect();
        assert_eq!(
            jm,
            [
                ("JAVA_HOME", false),
                ("JDK_HOME", true),
                ("CLASSPATH", false)
            ]
        );
        assert!(odkazy(&sys, &usr, "", &|_| None).0.is_empty());
    }
}
