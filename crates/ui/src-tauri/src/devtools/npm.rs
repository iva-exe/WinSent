//! npm: pozná rozbitou instalaci, navrhne opravu a plánuje aktualizaci
//! globálních balíčků po jednom.
//!
//! Proč nestačí `npm update -g`: npm při něm `engines.node` jen vypíše
//! jako varování a nainstaluje i to, co na tomhle Node.js nepoběží —
//! včetně sebe. Na Node 21 tak vzniklo npm 12, které pak nespustí nic,
//! ani vlastní opravu. Proto se balíčky aktualizují po jednom na verzi,
//! kterou Node.js unese, a npm samo zvlášť.
//!
//! Proč nestačí `npm -v`: rozbité npm ho vypíše a skončí nulou (verzi
//! čte dřív, než načte zbytek). Rozhoduje požadavek `engines.node`
//! z jeho package.json a skutečný čtecí příkaz (`npm ls -g`).

use super::{
    cista_verze, norm, paralelne, parse_npm_view, platne_id, porovnej, spust, splnuje_semver,
    DevInstall, DevTool, NpmVydani, Prostredi,
};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// npm, která neprošla ověřením po aktualizaci, i když podle souborů
/// vypadají v pořádku: složka → (verze, proč). Bez toho by je další
/// detekce zase označila za zdravé a tlačítko Opravit by se neukázalo.
/// Platí jen pro tu verzi — po opravě nebo ruční výměně se zapomene.
static NEPROSLA: Mutex<Option<HashMap<String, (String, String)>>> = Mutex::new(None);

fn neprosla<R>(f: impl FnOnce(&mut HashMap<String, (String, String)>) -> R) -> R {
    f(NEPROSLA
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashMap::new))
}

/// Čím npm opravit: npm přibalené k Node.js spuštěné přímo přes
/// node.exe. Přibalené `npm.cmd` nestačí — předává práci npm ve složce
/// globálních balíčků, tedy právě tomu rozbitému.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct OpravaNpm {
    pub node: PathBuf,
    pub cli: PathBuf,
    /// Verze přibalená k tomuhle Node.js — s ním poběží jistě.
    pub verze: String,
}

/// Jak npm zavolat přímo: node.exe + npm-cli.js. Bez `npm.cmd`, tedy
/// bez předávání jinému npm a bez dávkového souboru, přes který by
/// `balík@>=1.2` (znak `>`) neprošel bezpečně.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Volani {
    pub node: PathBuf,
    /// None = `node` je přímo npm (když se jeho npm-cli.js nenašlo).
    pub cli: Option<PathBuf>,
}

impl Volani {
    pub fn spust(
        &self,
        args: &[&str],
        limit: Duration,
        env: &Prostredi,
    ) -> Option<super::Vystup> {
        let cli = self.cli.as_ref().map(|c| c.to_string_lossy());
        let mut a: Vec<&str> = cli.as_deref().into_iter().collect();
        a.extend(args);
        spust(&self.node, &a, limit, env)
    }
}

fn cli_v(slozka: &Path) -> PathBuf {
    slozka.join(r"node_modules\npm\bin\npm-cli.js")
}

/// (verze, engines.node) z package.json npm v dané složce.
fn balicek_npm(slozka: &Path) -> Option<(String, Option<String>)> {
    let t = std::fs::read_to_string(slozka.join(r"node_modules\npm\package.json")).ok()?;
    cti_balicek(&t)
}

fn cti_balicek(text: &str) -> Option<(String, Option<String>)> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    Some((
        v.get("version")?.as_str()?.to_string(),
        v.get("engines")
            .and_then(|e| e.get("node"))
            .and_then(|n| n.as_str())
            .map(str::to_string),
    ))
}

/// Proč npm na tomhle Node.js nepoběží (None = poběží, nebo to nejde
/// říct — pak radši nic netvrdit).
fn proc_nepobezi(npm: &str, engines: Option<&str>, node: Option<&str>) -> Option<String> {
    let (e, n) = (engines?, node?);
    (splnuje_semver(n, e) == Some(false)).then(|| {
        format!(
            "npm {npm} na Node.js {n} nepoběží (vyžaduje Node.js {e}) — příkazy npm končí chybou ERR_REQUIRE_ESM, i když npm -v verzi ještě vypíše"
        )
    })
}

/// `prefix = …` ze souboru npmrc; `${APPDATA}` a spol. rozbalené.
fn prefix_z_npmrc(text: &str, hledej: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let h = text.lines().rev().find_map(|r| {
        let (k, v) = r.trim().split_once('=')?;
        (k.trim() == "prefix").then(|| v.trim().trim_matches(['"', '\'']).to_string())
    })?;
    let mut out = String::new();
    let mut zb = h.as_str();
    while let Some(a) = zb.find("${") {
        let b = zb[a..].find('}')? + a;
        out.push_str(&zb[..a]);
        out.push_str(&hledej(&zb[a + 2..b])?);
        zb = &zb[b + 1..];
    }
    out.push_str(zb);
    (!out.is_empty()).then(|| PathBuf::from(out))
}

/// Kam npm u daného Node.js instaluje globální balíčky a odkud to ví
/// (None = výchozí, složka Node.js). Pořadí jako npm: proměnná,
/// ~/.npmrc, npmrc přibalené k npm (instalátor Node.js v něm má
/// `prefix=${APPDATA}\npm`).
pub(super) fn prefix(env: &Prostredi, slozka_node: &Path) -> Option<(PathBuf, String)> {
    let hledej = |n: &str| env.prom(n);
    if let Some(p) = env.prom("npm_config_prefix") {
        return Some((PathBuf::from(p), "proměnná npm_config_prefix".into()));
    }
    let cti = |p: PathBuf| {
        let t = std::fs::read_to_string(&p).ok()?;
        prefix_z_npmrc(&t, &hledej).map(|x| (x, p.to_string_lossy().to_string()))
    };
    cti(env.profil.join(".npmrc"))
        .or_else(|| cti(slozka_node.join(r"node_modules\npm\npmrc")))
        .filter(|(p, _)| norm(p) != norm(slozka_node))
}

/// Node.js, pod kterými může npm běžet: (složka, verze, spustí ho terminál).
pub(super) type Nody = Vec<(PathBuf, Option<String>, bool)>;

pub(super) fn nody(tools: &[DevTool]) -> Nody {
    tools
        .iter()
        .filter(|t| t.id == "node")
        .flat_map(|t| &t.installs)
        .map(|i| (i.root.clone(), i.version.clone(), i.active))
        .collect()
}

/// npm, které se po spuštění `npm.cmd` z `slozka` opravdu rozběhne:
/// přibalené předá práci tomu ve složce globálních balíčků — když tam má
/// npm-cli.js (stejně se rozhoduje samo `npm.cmd`).
fn skutecna_slozka(slozka: &Path, prefix: Option<&Path>) -> PathBuf {
    match prefix {
        Some(p) if cli_v(p).is_file() => p.to_path_buf(),
        _ => slozka.to_path_buf(),
    }
}

/// Zapamatuje (nebo zapomene) výsledek ověření po aktualizaci.
pub(super) fn zapis_overeni(i: &DevInstall, vysl: &Result<(), String>) {
    let d = skutecna_slozka(&i.root, i.npm_prefix.as_deref());
    let verze = balicek_npm(&d).map(|(v, _)| v).unwrap_or_default();
    neprosla(|m| match vysl {
        Ok(()) => m.remove(&norm(&d)),
        Err(e) => m.insert(norm(&d), (verze, e.clone())),
    });
}

/// Nabídne další detekce u tohohle npm opravu? Zeptá se stejného kódu,
/// ať konzole neslibuje tlačítko, které se pak neukáže.
pub(super) fn nabidne_opravu(i: &DevInstall, nody: &Nody, env: &Prostredi) -> bool {
    let mut k = i.clone();
    (k.problem, k.oprava_npm) = (None, None);
    zkontroluj_jedno(&mut k, nody, env);
    k.oprava_npm.is_some()
}

/// Celý příkaz opravy pro ruční spuštění, když ji seznam nenabídne.
pub(super) fn prikaz_opravy(i: &DevInstall, nody: &Nody) -> Option<String> {
    let r = norm(&i.root);
    let (node, verze, _) = nody
        .iter()
        .find(|(k, _, _)| norm(k) == r)
        .or_else(|| nody.iter().find(|(_, _, a)| *a))?;
    let o = pribalena_oprava(node, verze.as_deref())?;
    Some(format!(
        "\"{}\" \"{}\" install -g npm@{}",
        o.node.display(),
        o.cli.display(),
        o.verze
    ))
}

/// npm přibalené k Node.js, když je zdravé a má čím opravovat.
fn pribalena_oprava(slozka_node: &Path, verze_node: Option<&str>) -> Option<OpravaNpm> {
    let cli = cli_v(slozka_node);
    let (verze, e) = balicek_npm(slozka_node).filter(|(v, _)| cista_verze(v))?;
    let zdrave = proc_nepobezi(&verze, e.as_deref(), verze_node).is_none()
        && !neprosla(|m| m.get(&norm(slozka_node)).is_some_and(|(v, _)| *v == verze));
    (zdrave && cli.is_file()).then(|| OpravaNpm {
        node: slozka_node.join("node.exe"),
        cli,
        verze,
    })
}

/// Doplní k instalacím npm, jestli na svém Node.js poběží, čím je
/// opravit a kam ukládají globální balíčky. Jen čtení souborů.
pub(super) fn zkontroluj_npm(tools: &mut [DevTool], env: &Prostredi) {
    let nody = nody(tools);
    let Some(t) = tools.iter_mut().find(|t| t.id == "npm") else {
        return;
    };
    for i in t.installs.iter_mut() {
        zkontroluj_jedno(i, &nody, env);
    }
}

fn zkontroluj_jedno(i: &mut DevInstall, nody: &Nody, env: &Prostredi) {
    let r = norm(&i.root);
    let ma_node = i.root.join("node.exe").is_file();
    if i.source.as_deref() == Some("nvm") && !ma_node {
        i.problem = Some(
            "Rozbitá instalace: ve složce verze nvm chybí node.exe. npm odsud by spustil jiný Node.js z PATH, takže ho WinSent neaktualizuje — složku jde smazat, nebo verzi doinstalovat přes nvm install".into(),
        );
        return;
    }
    // Node.js ve stejné složce, jinak ten, který spustí terminál.
    let node = nody
        .iter()
        .find(|(k, _, _)| norm(k) == r)
        .or_else(|| nody.iter().find(|(_, _, a)| *a));
    let Some((slozka_node, verze_node, aktivni)) = node else {
        return;
    };
    let vlastni = norm(slozka_node) == r;
    // npm, které se opravdu spustí: přibalené předává tomu v prefixu.
    let mut skutecne = i.root.clone();
    if vlastni {
        if let Some((p, odkud)) = prefix(env, slozka_node) {
            i.usage.push(format!(
                "Globální balíčky (npm -g) ukládá do {} — {odkud}",
                p.display()
            ));
            skutecne = skutecna_slozka(&i.root, Some(&p));
            i.npm_prefix = Some(p);
        }
    }
    let Some((verze, proc_)) = proc_rozbite(i, &skutecne, verze_node.as_deref()) else {
        return;
    };
    // Složku globálních balíčků může sdílet víc Node.js (jeden `prefix`
    // v ~/.npmrc). „Oprava“ pro ten starší by přepsala npm, které používá
    // terminál — a u něj by se pak nabízelo povýšení zpátky, pořád dokola.
    if skutecne != i.root && !aktivni {
        let cizi = nody.iter().find(|(k, v, a)| {
            norm(k) != norm(slozka_node)
                && (*a || prefix(env, k).is_some_and(|(p, _)| norm(&p) == norm(&skutecne)))
                && proc_rozbite(i, &skutecne, v.as_deref()).is_none()
        });
        if let Some((_, v, _)) = cizi {
            i.problem = Some(format!(
                "Sdílená složka globálních balíčků {} má npm {verze} pro jiný Node.js ({}) — na tomhle ({}) nepoběží. Nastav této verzi vlastní prefix",
                skutecne.display(),
                v.as_deref().unwrap_or("?"),
                verze_node.as_deref().unwrap_or("?")
            ));
            return;
        }
    }
    i.problem = Some(if skutecne == i.root {
        proc_
    } else {
        format!(
            "Tohle npm předává práci npm ve složce {} — a to je rozbité: {proc_}",
            skutecne.display()
        )
    });
    i.oprava_npm = pribalena_oprava(slozka_node, verze_node.as_deref());
}

/// (verze, proč) je npm ve složce rozbité; None = nic špatného nevíme.
fn proc_rozbite(i: &DevInstall, slozka: &Path, node: Option<&str>) -> Option<(String, String)> {
    let b = balicek_npm(slozka);
    if b.is_none() || !cli_v(slozka).is_file() {
        // Přerušená aktualizace nechá npm.cmd bez souborů, které spouští.
        // Tvrdit to jde jen tam, kde npm leží v node_modules vedle.
        let znama = slozka != i.root
            || i.source.as_deref() == Some("npm")
            || slozka.join(r"node_modules\npm").is_dir();
        return znama.then(|| {
            (
                b.map_or_else(|| "?".into(), |(v, _)| v),
                format!(
                    "npm ve složce {} je neúplné (chybí package.json nebo npm-cli.js) — nejspíš po přerušené aktualizaci",
                    slozka.display()
                ),
            )
        });
    }
    let (verze, engines) = b?;
    let proc_ = proc_nepobezi(&verze, engines.as_deref(), node).or_else(|| {
        neprosla(|m| {
            m.get(&norm(slozka))
                .filter(|(v, _)| *v == verze)
                .map(|(_, e)| e.clone())
        })
    })?;
    Some((verze, proc_))
}

/// Funkční npm pro dotazy (npm view, outdated): u rozbitého přes
/// přibalené npm-cli.js.
pub(super) fn volani(tools: &[DevTool], i: &DevInstall) -> Option<Volani> {
    if i.problem.is_some() {
        return i.oprava_npm.as_ref().map(|o| Volani {
            node: o.node.clone(),
            cli: Some(o.cli.clone()),
        });
    }
    let nody = &tools.iter().find(|t| t.id == "node")?.installs;
    let r = norm(&i.root);
    let node = nody
        .iter()
        .find(|n| norm(&n.root) == r)
        .or_else(|| nody.iter().find(|n| n.active))?
        .exe
        .clone()?;
    let cli = cli_v(&i.root);
    cli.is_file().then_some(Volani {
        node,
        cli: Some(cli),
    })
}

/// npm, kterým se má něco zeptat nebo nainstalovat: to z terminálu,
/// a když je rozbité, první, které jde zavolat.
pub(super) fn hlavni_npm(tools: &[DevTool]) -> Option<&DevInstall> {
    let t = tools.iter().find(|t| t.id == "npm")?;
    let mut v: Vec<&DevInstall> = t.installs.iter().collect();
    v.sort_by_key(|i| (i.problem.is_some() && i.oprava_npm.is_none(), !i.active));
    v.into_iter().next()
}

/// npm, které se dá přímo spustit jako příkaz (npm.cmd). None = žádné
/// zdravé není.
pub(super) fn zdrave(tools: &[DevTool]) -> Option<PathBuf> {
    hlavni_npm(tools)
        .filter(|i| i.problem.is_none())
        .and_then(|i| i.exe.clone())
}

/// Začátek příkazu, kterým jde odebrat globální balíček. npm samo sebe
/// odebírá přes npm přibalené k Node.js — jinak by si mazalo soubory,
/// ze kterých právě běží.
pub(super) fn pro_odinstalaci(
    tools: &[DevTool],
    tool: &DevTool,
    inst: &DevInstall,
) -> Option<Vec<String>> {
    let text = |p: &Path| p.to_string_lossy().to_string();
    if tool.id != "npm" {
        return zdrave(tools).map(|e| vec![text(&e)]);
    }
    let nody = &tools.iter().find(|t| t.id == "node")?.installs;
    nody.iter()
        .filter(|n| norm(&n.root) != norm(&inst.root))
        .find_map(|n| {
            let (v, e) = balicek_npm(&n.root)?;
            let ok = proc_nepobezi(&v, e.as_deref(), n.version.as_deref()).is_none();
            let cli = cli_v(&n.root);
            (ok && cli.is_file()).then(|| Some(vec![text(n.exe.as_ref()?), text(&cli)]))?
        })
}

/// Jména globálních balíčků ve složce prefixu — jen výpis složky.
pub(super) fn globalni(prefix: &Path) -> Vec<String> {
    let koren = prefix.join("node_modules");
    let slozky = |d: &Path| -> Vec<String> {
        std::fs::read_dir(d)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| !n.starts_with('.'))
            .collect()
    };
    let mut out = Vec::new();
    for n in slozky(&koren) {
        if n.starts_with('@') {
            out.extend(slozky(&koren.join(&n)).iter().map(|b| format!("{n}/{b}")));
        } else if !matches!(n.as_str(), "npm" | "corepack") {
            out.push(n);
        }
    }
    out.sort();
    out
}

/// Řádek ~/.npmrc, který posílá globální balíčky do složky `r`.
pub(super) fn npmrc_miri(env: &Prostredi, r: &str) -> Vec<String> {
    let f = env.profil.join(".npmrc");
    let Ok(t) = std::fs::read_to_string(&f) else {
        return Vec::new();
    };
    prefix_z_npmrc(&t, &|n| env.prom(n))
        .filter(|p| super::pod(&norm(p), r))
        .map(|p| format!("{}: prefix = {}", f.display(), p.display()))
        .into_iter()
        .collect()
}

/// Výstup npm, který znamená „npm samo nejde spustit“ (ne „příkaz npm
/// selhal“).
pub(super) fn nejde_spustit(text: &str) -> bool {
    [
        "ERR_REQUIRE_ESM",
        "ERR_MODULE_NOT_FOUND",
        "MODULE_NOT_FOUND",
        "SyntaxError:",
        "ReferenceError:",
    ]
    .iter()
    .any(|v| text.contains(v))
}

/// Ověření po aktualizaci skutečným čtecím příkazem. `npm ls` vrací 1
/// i kvůli nesplněným peer závislostem — rozhoduje, jestli vypsalo JSON.
pub(super) fn over_vystup_ls(out: &str, err: &str) -> Result<(), String> {
    let json = serde_json::from_str::<serde_json::Value>(out.trim()).is_ok_and(|v| v.is_object());
    if json && !nejde_spustit(err) {
        return Ok(());
    }
    let proc_ = err
        .lines()
        .chain(out.lines())
        .map(str::trim)
        .find(|r| nejde_spustit(r) || r.contains("rror"))
        .unwrap_or("bez výstupu");
    Err(format!("npm po aktualizaci nejde spustit: {proc_}"))
}

// ─────────────────────────── plán po balíčcích ───────────────────────────

/// Jméno balíčku npm, které smí do příkazu: `node-red`, `@angular/cli`.
pub(super) fn platny_balik(s: &str) -> bool {
    match s.strip_prefix('@') {
        Some(z) => z
            .split_once('/')
            .is_some_and(|(a, b)| platne_id(a) && platne_id(b)),
        None => platne_id(s),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Polozka {
    pub balik: String,
    pub ted: Option<String>,
    /// Verze, na kterou aktualizovat, nebo proč ne.
    pub cil: Result<String, String>,
}

/// `npm view "<balík>@>=<teď>" version engines.node --json`: jedna verze
/// je objekt (nebo holý text), víc verzí pole.
fn parse_vydani(text: &str) -> Vec<NpmVydani> {
    match serde_json::from_str::<serde_json::Value>(text.trim()) {
        Ok(serde_json::Value::Array(a)) => a
            .iter()
            .filter_map(|v| parse_npm_view(&v.to_string()))
            .collect(),
        Ok(_) => parse_npm_view(text).into_iter().collect(),
        Err(_) => Vec::new(),
    }
}

/// Nainstalovaná verze balíčku jako číslo k porovnání.
#[derive(Debug, Clone, PartialEq)]
struct Nyni {
    cislo: String,
    /// „5.7.0-beta“: stabilní 5.7.0 je proti ní novější, 5.6.3 ne.
    zkusebni: bool,
}

/// None = verzi nejde porovnat (git, odkaz na složku).
fn cti_nyni(ted: &str) -> Option<Nyni> {
    let t = ted.trim().trim_start_matches('v');
    let bez_sestaveni = t.split('+').next().unwrap_or(t);
    let (cislo, zkusebni) = match bez_sestaveni.split_once('-') {
        Some((c, _)) => (c, true),
        None => (bez_sestaveni, false),
    };
    cista_verze(cislo).then(|| Nyni {
        cislo: cislo.into(),
        zkusebni,
    })
}

/// Nejvyšší vydání novější než `ted`, které tenhle Node.js unese. Nad
/// `nejnovejsi` (značka latest) se nejde — tam bývají zkušební řady.
fn vyber(
    vydani: &[NpmVydani],
    ted: Option<&Nyni>,
    nejnovejsi: &str,
    node: &str,
) -> Result<String, String> {
    let unese = |v: &NpmVydani| match v.engines.as_deref() {
        None => true,
        Some(e) => splnuje_semver(node, e) == Some(true),
    };
    let nej = vydani
        .iter()
        .filter(|v| cista_verze(&v.verze) && unese(v))
        .filter(|v| porovnej(&v.verze, nejnovejsi) != Ordering::Greater)
        .max_by(|a, b| porovnej(&a.verze, &b.verze));
    let nova = |v: &str| {
        ted.is_none_or(|t| match porovnej(&t.cislo, v) {
            Ordering::Less => true,
            Ordering::Equal => t.zkusebni,
            Ordering::Greater => false,
        })
    };
    match nej {
        Some(v) if nova(&v.verze) => Ok(v.verze.clone()),
        _ => {
            let e = vydani
                .iter()
                .find(|v| v.verze == nejnovejsi)
                .and_then(|v| v.engines.clone());
            Err(match e {
                Some(e) => format!(
                    "verze {nejnovejsi} vyžaduje Node.js {e}, tady běží {node} — nejdřív aktualizuj Node.js"
                ),
                None => format!("verzi {nejnovejsi} se nepodařilo ověřit proti Node.js {node}"),
            })
        }
    }
}

/// `npm outdated -g --json` → (balík, teď, nejnovější). npm samo tu
/// není: aktualizuje se zvlášť, na verzi podle Node.js.
fn parse_outdated(text: &str) -> Option<Vec<(String, Option<String>, String)>> {
    let t = text.trim();
    if t.is_empty() {
        return Some(Vec::new());
    }
    let v: serde_json::Value = serde_json::from_str(t).ok()?;
    let o = v.as_object()?;
    if o.contains_key("error") && o.get("error")?.get("code").is_some() {
        return None;
    }
    let mut out: Vec<_> = o
        .iter()
        .filter(|(k, _)| k.as_str() != "npm" && platny_balik(k))
        .filter_map(|(k, i)| {
            // Balík nainstalovaný dvakrát vrací npm jako pole.
            let i = i.as_array().and_then(|a| a.first()).unwrap_or(i);
            let s = |n: &str| i.get(n).and_then(|x| x.as_str()).map(str::to_string);
            Some((k.clone(), s("current"), s("latest")?))
        })
        // „linked“/„git“ místo verze: vlastní nebo cizí zdroj, nesahat.
        .filter(|(_, _, l)| cista_verze(l))
        .collect();
    out.sort();
    Some(out)
}

/// Na co se zeptat registru, nebo proč balíček nechat být. Neznámá
/// současná verze se nikdy nebere jako „žádná“ — `@latest` by zkušební
/// 5.7.0-beta potichu vrátilo na starší 5.6.3.
fn od_ceho(ted: Option<&str>, nejnovejsi: &str) -> Result<Option<Nyni>, String> {
    let Some(t) = ted else {
        return Ok(None);
    };
    let n = cti_nyni(t).ok_or_else(|| format!("verzi {t} nejde porovnat — nech ji být"))?;
    if n.zkusebni && porovnej(&n.cislo, nejnovejsi) == Ordering::Greater {
        return Err(format!(
            "nainstalovaná je zkušební verze {t}, novější než stabilní {nejnovejsi}"
        ));
    }
    Ok(Some(n))
}

/// Zastaralé globální balíčky a verze, které Node.js unese. Síť.
pub(super) fn zjisti_plan(
    v: &Volani,
    node: &str,
    env: &Prostredi,
) -> Result<Vec<Polozka>, String> {
    let o = v.spust(&["outdated", "-g", "--json"], Duration::from_secs(60), env);
    let o = o.ok_or("npm outdated: nespustil se nebo nestihl odpovědět")?;
    if nejde_spustit(&o.err) {
        return Err("npm nejde spustit — nejdřív ho oprav (tlačítko Opravit u npm)".into());
    }
    let seznam = parse_outdated(&o.out).ok_or("npm outdated nevrátil seznam (síť?)")?;
    Ok(paralelne(seznam, 4, |(balik, ted, nejnovejsi)| {
        let od = match od_ceho(ted.as_deref(), &nejnovejsi) {
            Ok(od) => od,
            Err(e) => {
                return Polozka {
                    balik,
                    ted,
                    cil: Err(e),
                }
            }
        };
        let dotaz = match &od {
            Some(t) => format!("{balik}@>={}", t.cislo),
            None => format!("{balik}@latest"),
        };
        let cil = v
            .spust(
                &["view", &dotaz, "version", "engines.node", "--json"],
                Duration::from_secs(30),
                env,
            )
            .map(|x| parse_vydani(&x.out))
            .filter(|x| !x.is_empty())
            .ok_or_else(|| "npm view nevrátil verze".to_string())
            .and_then(|x| vyber(&x, od.as_ref(), &nejnovejsi, node));
        Polozka { balik, ted, cil }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vy(v: &str, e: Option<&str>) -> NpmVydani {
        NpmVydani {
            verze: v.into(),
            engines: e.map(str::to_string),
        }
    }

    #[test]
    fn rozbite_npm_podle_engines() {
        // Skutečný případ: npm 12.2.3 na Node 21 — npm -v projde, zbytek ne.
        let (v, e) = cti_balicek(
            r#"{"name":"npm","version":"12.2.3","engines":{"node":"^22.22.2 || ^24.15.0 || >=26.0.0"}}"#,
        )
        .unwrap();
        let p = proc_nepobezi(&v, e.as_deref(), Some("21.0.0")).unwrap();
        assert!(p.contains("12.2.3") && p.contains("21.0.0"), "{p}");
        assert_eq!(proc_nepobezi(&v, e.as_deref(), Some("24.15.0")), None);
        assert_eq!(
            proc_nepobezi("10.9.11", Some("^18.17.0 || >=20.5.0"), Some("21.0.0")),
            None
        );
        // Bez verze Node.js nebo bez engines se nic netvrdí.
        assert_eq!(proc_nepobezi(&v, e.as_deref(), None), None);
        assert_eq!(proc_nepobezi(&v, None, Some("21.0.0")), None);

        // Ověření čtecím příkazem: exit kód nestačí, musí přijít JSON.
        assert!(over_vystup_ls(r#"{"name":"lib","dependencies":{}}"#, "npm ERR! missing peer").is_ok());
        let e = over_vystup_ls("", "Error [ERR_REQUIRE_ESM]: require() of ES Module x").unwrap_err();
        assert!(e.contains("ERR_REQUIRE_ESM"), "{e}");
        assert!(over_vystup_ls("12.2.3", "").is_err());
    }

    #[test]
    fn plan_po_balicich_podle_engines() {
        // node-red 5 chce Node 22.9, na 21 je nejvýš řada 4.
        let v = parse_vydani(
            r#"[{"version":"4.0.0","engines.node":">=18.5"},{"version":"4.1.2","engines.node":">=18.5"},{"version":"5.0.10","engines.node":">=22.9"},{"version":"6.0.0-beta.1","engines.node":">=18"}]"#,
        );
        assert_eq!(v.len(), 4);
        let n = |v: &str| cti_nyni(v);
        assert_eq!(vyber(&v, n("4.0.0").as_ref(), "5.0.10", "21.0.0"), Ok("4.1.2".into()));
        assert_eq!(vyber(&v, n("4.0.0").as_ref(), "5.0.10", "22.12.0"), Ok("5.0.10".into()));
        let e = vyber(&v, n("4.1.2").as_ref(), "5.0.10", "21.0.0").unwrap_err();
        assert!(e.contains(">=22.9") && e.contains("21.0.0"), "{e}");
        // Nad značku latest se nejde.
        let v = [vy("1.0.0", None), vy("2.0.0", None)];
        assert!(vyber(&v, n("1.0.0").as_ref(), "1.0.0", "21.0.0").is_err());
        // Zkušební verze: na nižší stabilní se nejde, na stejnou ano.
        let e = od_ceho(Some("5.7.0-beta"), "5.6.3").unwrap_err();
        assert!(e.contains("zkušební") && e.contains("5.6.3"), "{e}");
        let od = od_ceho(Some("5.7.0-beta"), "5.7.0").unwrap().unwrap();
        assert_eq!(od.cislo, "5.7.0");
        assert_eq!(
            vyber(&[vy("5.7.0", None)], Some(&od), "5.7.0", "21.0.0"),
            Ok("5.7.0".into())
        );
        assert!(vyber(&[vy("5.6.3", None)], Some(&od), "5.7.0", "21.0.0").is_err());
        assert!(od_ceho(Some("git+ssh://x"), "1.0.0").is_err());
        assert_eq!(od_ceho(None, "1.0.0"), Ok(None));
        // Jediná verze: objekt, nebo holý text.
        assert_eq!(parse_vydani(r#"{"version":"5.0.10","engines.node":">=22.9"}"#).len(), 1);
        assert_eq!(parse_vydani(r#""1.2.3""#), [vy("1.2.3", None)]);
        assert!(parse_vydani("npm ERR!").is_empty());
    }

    #[test]
    fn outdated_bez_npm_a_podvrzenych_jmen() {
        let o = parse_outdated(
            r#"{"npm":{"current":"10.9.11","latest":"12.2.3"},"@angular/cli":{"current":"17.0.0","latest":"18.1.0"},"x & calc":{"current":"1.0.0","latest":"2.0.0"},"moje":{"current":"1.0.0","latest":"linked"}}"#,
        )
        .unwrap();
        assert_eq!(
            o,
            [("@angular/cli".into(), Some("17.0.0".into()), "18.1.0".into())]
        );
        assert_eq!(parse_outdated(""), Some(vec![]));
        assert_eq!(parse_outdated(r#"{"error":{"code":"ENOTFOUND"}}"#), None);
        assert!(platny_balik("node-red") && !platny_balik("@x") && !platny_balik("--registry"));
        assert!(!platny_balik("@a/../b"));
    }

    #[test]
    fn prefix_z_npmrc_a_osirela_slozka_nvm() {
        let h = |n: &str| (n == "APPDATA").then(|| r"C:\Users\X\AppData\Roaming".to_string());
        assert_eq!(
            prefix_z_npmrc("; kom\r\nprefix=${APPDATA}\\npm\r\n", &h),
            Some(PathBuf::from(r"C:\Users\X\AppData\Roaming\npm"))
        );
        assert_eq!(prefix_z_npmrc("registry=https://x\n", &h), None);
        assert_eq!(prefix_z_npmrc("prefix=${NEZNAMA}\\npm", &h), None);

        // nvm\v14.16.1 s npm.cmd, ale bez node.exe (skutečný stav).
        let t = std::env::temp_dir().join(format!("ws-nvm-osirela-{}", std::process::id()));
        let d = t.join("v14.16.1");
        std::fs::create_dir_all(&d).unwrap();
        let mut i = super::super::tests::inst(
            "m",
            &d.join("npm.cmd").to_string_lossy(),
            Some("nvm"),
            Some("6.14.12"),
        );
        let env = Prostredi::z_hodnot(Vec::new(), Vec::new());
        let nody = vec![(
            PathBuf::from(r"C:\Program Files\nodejs"),
            Some("21.0.0".to_string()),
            true,
        )];
        zkontroluj_jedno(&mut i, &nody, &env);
        assert!(i.problem.as_deref().unwrap().contains("chybí node.exe"));
        assert_eq!(i.oprava_npm, None);
        let _ = std::fs::remove_dir_all(&t);
    }

    /// Falešná složka s npm (a případně node.exe) — jen soubory.
    fn npm_do(d: &Path, verze: &str, engines: &str, node: bool) {
        let b = d.join(r"node_modules\npm\bin");
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(
            d.join(r"node_modules\npm\package.json"),
            format!(r#"{{"version":"{verze}","engines":{{"node":"{engines}"}}}}"#),
        )
        .unwrap();
        std::fs::write(b.join("npm-cli.js"), "").unwrap();
        std::fs::write(d.join("npm.cmd"), "").unwrap();
        if node {
            std::fs::write(d.join("node.exe"), "").unwrap();
        }
    }

    #[test]
    fn sdileny_prefix_a_neuplne_npm() {
        let t = std::env::temp_dir().join(format!("ws-npm-prefix-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let (n21, n24, pre) = (t.join("n21"), t.join("n24"), t.join("prefix"));
        npm_do(&n21, "10.2.0", "^18.17.0 || >=20.5.0", true);
        npm_do(&n24, "11.5.0", "^20.17.0 || >=22.9.0", true);
        npm_do(&pre, "12.2.3", "^22.22.2 || ^24.15.0 || >=26.0.0", false);
        let env = Prostredi::z_hodnot(
            vec![("npm_config_prefix".into(), pre.to_string_lossy().to_string())],
            Vec::new(),
        );
        let i = |d: &Path, zdroj| {
            super::super::tests::inst("i", &d.join("npm.cmd").to_string_lossy(), Some(zdroj), None)
        };
        let v = |s: &str| Some(s.to_string());
        // Terminál spouští Node 24: jeho npm 12 se kvůli Node 21 nesmí snížit.
        let nody = vec![(n21.clone(), v("21.0.0"), false), (n24.clone(), v("24.15.0"), true)];
        let mut a = i(&n21, "installer");
        zkontroluj_jedno(&mut a, &nody, &env);
        let p = a.problem.clone().unwrap();
        assert!(p.contains("vlastní prefix") && p.contains("24.15.0"), "{p}");
        assert_eq!(a.oprava_npm, None);
        let mut b = i(&n24, "installer");
        zkontroluj_jedno(&mut b, &nody, &env);
        assert_eq!(b.problem, None);
        // Je-li Node 21 ten z terminálu, oprava se nabídne.
        let nody = vec![(n21.clone(), v("21.0.0"), true), (n24.clone(), v("24.15.0"), false)];
        let mut a = i(&n21, "installer");
        zkontroluj_jedno(&mut a, &nody, &env);
        assert_eq!(a.oprava_npm.as_ref().unwrap().verze, "10.2.0");

        // Zdravé podle engines, ale ověření po aktualizaci neprošlo.
        npm_do(&pre, "10.9.0", "^18.17.0 || >=20.5.0", false);
        let mut g = i(&pre, "npm");
        zkontroluj_jedno(&mut g, &nody, &env);
        assert_eq!(g.problem, None);
        zapis_overeni(&g, &Err("npm po aktualizaci nejde spustit: x".into()));
        assert!(nabidne_opravu(&g, &nody, &env));
        zapis_overeni(&g, &Ok(()));
        assert!(!nabidne_opravu(&g, &nody, &env));
        // Přerušená aktualizace: npm.cmd zbylo, npm-cli.js ne.
        std::fs::remove_file(cli_v(&pre)).unwrap();
        zkontroluj_jedno(&mut g, &nody, &env);
        assert!(g.problem.as_deref().unwrap().contains("neúplné"));
        assert_eq!(g.oprava_npm.as_ref().unwrap().verze, "10.2.0");
        assert!(prikaz_opravy(&g, &nody).unwrap().ends_with("install -g npm@10.2.0"));
        // Přibalené pak nic nepředává a jede samo.
        let mut a = i(&n21, "installer");
        zkontroluj_jedno(&mut a, &nody, &env);
        assert_eq!(a.problem, None);
        let _ = std::fs::remove_dir_all(&t);
    }
}
