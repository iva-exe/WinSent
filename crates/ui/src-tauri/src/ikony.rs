//! Záložní ikony procesů a programů — když služba ikonu nemá.
//!
//! Služba vytahuje ikonu z .exe (PE resource) a z DisplayIcon své
//! identity. Pořád ale zbývají řádky bez ikony: .exe, které žádnou
//! nemá (Claude Code, nástroje z Go/Rustu, služby), nebo z ní zbylo jen
//! generické „okýnko" Windows (`win_sys::icon::je_genericka` ho zahodí).
//! Tady se zkouší další zdroje, v pořadí od nejvěrohodnějšího:
//!
//!   1. ikona samotného souboru (pro cesty, které služba neviděla),
//!   2. zdroje Windows: logo balíčku (AppxManifest.xml), DisplayIcon
//!      programu z odinstalačního registru, jehož instalace .exe
//!      obsahuje, a IconLocation zástupce v nabídce Start, který na
//!      .exe míří,
//!   3. přibalená ikona značky (static/appikony, dashboard-icons,
//!      Apache-2.0) — ale JEN když sedí jméno .exe A ZÁROVEŇ platný
//!      podpis vydavatele nebo instalační složka té aplikace pod
//!      Program Files (tam běžný uživatel psát nesmí).
//!      Podvržený `discord.exe` ve Stažených ikonu Discordu nedostane.
//!
//! Zbytek (systémové procesy, nic nenalezeno) řeší UI ikonou z lucide
//! (lib/ikonyzaloha.js). Běží v UI hostiteli jako přihlášený uživatel:
//! per-user balíčky, HKCU a jeho nabídka Start jsou vidět jen odsud.
//!
//! Jen čtení, na vyžádání, s cache — žádné smyčky na pozadí. Indexy
//! odinstalačního registru a zástupců se stavějí až při prvním dotazu,
//! který je potřebuje, a obnovují se nejdřív po deseti minutách.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;

/// Výsledek pro UI: buď hotový obrázek (RGBA jako `query_icon`), nebo
/// jméno přibaleného SVG ze static/appikony.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "druh", rename_all = "lowercase")]
pub enum Zaloha {
    Obraz { w: u32, h: u32, rgba: Vec<u8> },
    Znacka { soubor: &'static str },
}

impl Zaloha {
    fn z(i: win_sys::icon::IconRgba) -> Self {
        Zaloha::Obraz {
            w: i.w,
            h: i.h,
            rgba: i.rgba,
        }
    }
}

/// Jak dlouho platí indexy registru a nabídky Start. Instalace za běhu
/// se tak projeví nejpozději po téhle době — a nic se neobnovuje samo.
const PLATNOST_INDEXU: Duration = Duration::from_secs(600);

/// Strop cache výsledků. Různých .exe bývá pár desítek; strop jen
/// hlídá, ať dlouhý běh nenafukuje paměť UI.
const STROP_CACHE: usize = 512;

/// Záložní ikona pro proces (`pid`), soubor (`path`) nebo položku
/// složky „Aplikace" (`aumid`). Cesta má přednost; z PID si ji
/// hostitel zjistí sám (QueryFullProcessImageName funguje i pro cizí
/// procesy jen s omezeným přístupem). Proces bez cesty (System,
/// Registry) nic nedostane — ty řeší UI.
///
/// `exe` = jméno image, které volající u řádku čeká. PID se mezitím
/// mohl recyklovat (proces skončil, Windows číslo dal jinému); když
/// jméno souboru na cestě nesedí, je to cizí proces a nic se nevrací —
/// jinak by řádek dostal (a UI si zapamatovalo) ikonu jiného programu.
pub fn zaloha(
    pid: Option<u32>,
    path: Option<String>,
    aumid: Option<String>,
    exe: Option<String>,
) -> Option<Zaloha> {
    let surova = path
        .map(|p| p.trim().trim_matches('"').to_string())
        .filter(|p| !p.is_empty())
        .or_else(|| {
            pid.filter(|p| *p > 4)
                .and_then(win_sys::procinfo::image_path)
        })
        .or_else(|| aumid.as_deref().and_then(cesta_z_aumid))?;
    let cesta = mistni_cesta(&surova)?;
    if let Some(e) = exe.as_deref().map(str::trim).filter(|e| !e.is_empty()) {
        let jmeno = Path::new(&cesta)
            .file_name()?
            .to_string_lossy()
            .to_lowercase();
        if jmeno != e.to_lowercase() {
            return None;
        }
    }
    if !Path::new(&cesta).is_file() {
        return None;
    }
    let klic = cesta.to_lowercase();
    // Buňka na klíč: souběžné dotazy na týž .exe (deset procesů jedné
    // aplikace, celá tabulka najednou po startu služby) počítají jednou
    // — ostatní na `get_or_init` počkají a vezmou hotový výsledek.
    let bunka = {
        let Ok(mut c) = CACHE.get_or_init(|| Mutex::new(HashMap::new())).lock() else {
            return s_com(|| spocitej(&cesta));
        };
        if c.len() >= STROP_CACHE && !c.contains_key(&klic) {
            c.clear();
        }
        Arc::clone(c.entry(klic).or_default())
    };
    bunka.get_or_init(|| s_com(|| spocitej(&cesta))).clone()
}

/// Ověřená místní cesta pro všechny další kroky, nebo None.
///
/// Pustí jen tvar `X:\…` — UNC (`\\server\share`), `\\?\`, `\\.\`
/// i relativní cesty pryč. Na UNC by už samotné `is_file()` otevřelo
/// SMB spojení a Windows by serveru poslal přihlašovací údaje
/// uživatele, jen protože se zobrazila stránka s takovým příkazem.
///
/// Pak `GetFullPathNameW` + `GetLongPathNameW` (`fspath::full_long_path`):
/// `..` se sbalí a 8.3 jména rozvinou DŘÍV, než cestu porovnají brány
/// níž (obvyklá složka, InstallLocation, zástupci). Win32 totiž `..`
/// skládá lexikálně — `C:\Program Files (x86)\Steam\..\..\Users\…\steam.exe`
/// projde `is_file()` a jako text začíná Program Files, ale soubor leží
/// ve složce, kam smí psát kdokoli.
fn mistni_cesta(p: &str) -> Option<String> {
    let tvar_x = |s: &str| {
        let b = s.as_bytes();
        b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
    };
    if !tvar_x(p) {
        return None;
    }
    let plna = win_sys::fspath::full_long_path(p)?;
    // Pojistka: výsledek musí být zase `X:\…` a bez `..`.
    (tvar_x(&plna) && !plna.split(['\\', '/']).any(|c| c == "..")).then_some(plna)
}

/// Cesta k .exe z AUMID klasického programu ve složce „Aplikace".
/// Program bez vlastního AppUserModelID tam vystupuje cestou ke svému
/// .exe — buď plnou, nebo s GUID známé složky na začátku
/// (`{6D809377-…}\Vendor\App\app.exe` = Program Files). AUMID balíčků
/// (`Vendor.App_hash!App`) cestou nejsou a vrací None.
fn cesta_z_aumid(aumid: &str) -> Option<String> {
    let a = aumid.trim();
    if !a.to_ascii_lowercase().ends_with(".exe") {
        return None;
    }
    if let Some(zbytek) = a.strip_prefix('{') {
        let (guid, za) = zbytek.split_once('}')?;
        let guid = windows::core::GUID::try_from(guid).ok()?;
        return Some(format!("{}{za}", znama_slozka(&guid)?));
    }
    let b = a.as_bytes();
    (b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\')
        .then(|| a.to_string())
}

/// Cesta známé složky (KNOWNFOLDERID) aktuálního uživatele.
fn znama_slozka(id: &windows::core::GUID) -> Option<String> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    // SAFETY: řetězec od shellu se po zkopírování uvolní CoTaskMemFree.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const core::ffi::c_void));
        s.filter(|s| !s.is_empty())
    }
}

type Bunka = Arc<OnceLock<Option<Zaloha>>>;
static CACHE: OnceLock<Mutex<HashMap<String, Bunka>>> = OnceLock::new();

/// Spustí `f` s COM inicializovaným pro tohle vlákno (zástupce, WIC).
/// Stejný vzor jako `launch::ikona_polozky`: když vlákno COM už má
/// v jiném režimu, nic se neuvolňuje.
fn s_com<T>(f: impl FnOnce() -> T) -> T {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    // SAFETY: párové volání; CoUninitialize jen po úspěšném CoInitializeEx.
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let r = f();
    if hr.is_ok() {
        unsafe { CoUninitialize() };
    }
    r
}

fn spocitej(cesta: &str) -> Option<Zaloha> {
    // 1. Ikona souboru samotného (bez generického okýnka).
    if let Some(i) = win_sys::icon::extract(cesta) {
        return Some(Zaloha::z(i));
    }
    let lc = cesta.to_lowercase();
    let koreny = Koreny::z_prostredi();
    // 2a. Logo balíčku MSIX/AppX, do kterého .exe patří.
    if let Some(i) = logo_balicku(cesta, &koreny) {
        return Some(Zaloha::z(i));
    }
    // 2b. DisplayIcon programu, v jehož instalaci .exe leží.
    if let Some(spec) = arp_ikona(&lc, &koreny) {
        if let Some(i) = win_sys::icon::extract_spec(&spec) {
            return Some(Zaloha::z(i));
        }
    }
    // 2c. Zástupce v nabídce Start, který na .exe míří a nese vlastní
    //     IconLocation (cíl sám už ikonu nedal).
    if let Some(i) = ikona_zastupce(&lc) {
        return Some(Zaloha::z(i));
    }
    // 3. Přibalená ikona značky — jen se splněnou pojistkou.
    znacka_pro(&lc, &koreny, || {
        let s = win_sys::trust::signer_subject(Path::new(cesta));
        if s.valid {
            s.subject
        } else {
            None
        }
    })
    .map(|soubor| Zaloha::Znacka { soubor })
}

// ── Kořeny obvyklých instalačních složek ───────────────────────────

/// Kořeny, pod kterými aplikace obvykle bydlí. Vše malými písmeny,
/// bez koncového lomítka.
#[derive(Debug, Default, Clone)]
pub struct Koreny {
    pub pf: Vec<String>,
    pub lad: Option<String>,
    pub ad: Option<String>,
    pub pd: Option<String>,
    pub home: Option<String>,
    pub windir: Option<String>,
}

impl Koreny {
    fn z_prostredi() -> Self {
        let v = |n: &str| {
            std::env::var(n)
                .ok()
                .map(|s| s.trim_end_matches('\\').to_lowercase())
                .filter(|s| s.len() > 3)
        };
        let mut pf: Vec<String> = ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"]
            .iter()
            .filter_map(|n| v(n))
            .collect();
        pf.dedup();
        Koreny {
            pf,
            lad: v("LOCALAPPDATA"),
            ad: v("APPDATA"),
            pd: v("ProgramData"),
            home: v("USERPROFILE"),
            windir: v("SystemRoot"),
        }
    }
}

/// Leží .exe v jedné z obvyklých složek aplikace? Vzor je
/// `pf:relativní\cesta` (pod Program Files, obě varianty).
/// Hvězdička na konci = předpona jména složky („Microsoft Visual Studio*").
///
/// Jiné kořeny tu záměrně nejsou. Složka je důkaz jen tam, kam běžný
/// uživatel psát nesmí. Do %LOCALAPPDATA%, %APPDATA%, profilu,
/// podsložek ProgramData, kořene disku („C:\Riot Games", USB disk)
/// i do libovolné `…\steamapps\common\` si složku se správným jménem
/// založí kdokoli. Tam by „obvyklá složka" byla jen shoda jména.
/// Aplikace odtamtud dostanou značku přes platný podpis vydavatele.
pub fn v_obvykle_slozce(exe_lc: &str, vzory: &[&str], k: &Koreny) -> bool {
    vzory.iter().any(|vzor| {
        let Some((druh, rel)) = vzor.split_once(':') else {
            return false;
        };
        let rel = rel.to_lowercase();
        let (rel, predpona) = match rel.strip_suffix('*') {
            Some(r) => (r.to_string(), true),
            None => (format!("{rel}\\"), false),
        };
        let pod = |zaklad: &str| {
            exe_lc
                .strip_prefix(zaklad)
                .and_then(|z| z.strip_prefix('\\'))
                .is_some_and(|z| z.starts_with(&rel) && (predpona || z.len() > rel.len()))
        };
        druh == "pf" && k.pf.iter().any(|p| pod(p))
    })
}

// ── Přibalené ikony značek ──────────────────────────────────────────

/// Jedna značka: SVG ve static/appikony, jména jejích .exe, jádra jmen
/// podepisujících (viz `jadro_jmena`) a obvyklé instalační složky.
pub struct Znacka {
    pub soubor: &'static str,
    pub exe: &'static [&'static str],
    pub podpis: &'static [&'static str],
    pub slozky: &'static [&'static str],
}

const fn z(
    soubor: &'static str,
    exe: &'static [&'static str],
    podpis: &'static [&'static str],
    slozky: &'static [&'static str],
) -> Znacka {
    Znacka {
        soubor,
        exe,
        podpis,
        slozky,
    }
}

/// Přípony právních forem, které se z konce jména podepisujícího
/// odříznou: „Discord Inc." i „Discord, Inc" pak dají shodně „discord".
const PRAVNI_FORMY: &[&str] = &[
    "inc",
    "incorporated",
    "llc",
    "l",
    "ltd",
    "limited",
    "corp",
    "corporation",
    "co",
    "company",
    "gmbh",
    "ag",
    "ab",
    "as",
    "asa",
    "aps",
    "sa",
    "s",
    "a",
    "à",
    "bv",
    "b",
    "v",
    "nv",
    "oy",
    "oyj",
    "pbc",
    "srl",
    "sro",
    "r",
    "o",
    "plc",
    "pty",
    "pte",
    "kk",
    "fz",
    "sarl",
    "sas",
    "spa",
    "se",
    "ou",
    "lp",
    "llp",
    "sia",
    "ood",
];

/// Jádro jména podepisujícího: malá písmena, jen slova, bez právní
/// formy na konci. Porovnává se CELÉ jádro, ne podřetězec — „Discord
/// Fan Club s.r.o." dá „discord fan club" a za Discord neprojde.
pub fn jadro_jmena(cn: &str) -> String {
    let lc = cn.to_lowercase();
    let mut slova: Vec<&str> = lc
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    while slova.len() > 1 && slova.last().is_some_and(|s| PRAVNI_FORMY.contains(s)) {
        slova.pop();
    }
    slova.join(" ")
}

fn sedi_jmeno(soubor_lc: &str, vzor: &str) -> bool {
    match vzor.strip_suffix('*') {
        Some(p) => soubor_lc.starts_with(p) && soubor_lc.ends_with(".exe"),
        None => soubor_lc == vzor,
    }
}

/// Ikona značky pro .exe (cesta malými písmeny), nebo None. Pojistka:
/// jméno .exe sedí A (obvyklá složka aplikace pod Program Files NEBO
/// platný podpis jejího vydavatele). Cesta musí být už rozvinutá
/// (`mistni_cesta`), jinak by `..` v ní prošlo přes Program Files. `podpis` vrací jméno podepisujícího jen u PLATNÉHO
/// podpisu a volá se nejvýš jednou — ověření stojí desítky ms.
pub fn znacka_pro(
    exe_lc: &str,
    k: &Koreny,
    podpis: impl FnOnce() -> Option<String>,
) -> Option<&'static str> {
    let jmeno = exe_lc.rsplit('\\').next().unwrap_or(exe_lc);
    let kandidati: Vec<&Znacka> = ZNACKY
        .iter()
        .filter(|z| z.exe.iter().any(|v| sedi_jmeno(jmeno, v)))
        .collect();
    if kandidati.is_empty() {
        return None;
    }
    if let Some(z) = kandidati
        .iter()
        .find(|z| v_obvykle_slozce(exe_lc, z.slozky, k))
    {
        return Some(z.soubor);
    }
    if !kandidati.iter().any(|z| !z.podpis.is_empty()) {
        return None;
    }
    let jadro = jadro_jmena(&podpis()?);
    kandidati
        .iter()
        .find(|z| z.podpis.contains(&jadro.as_str()))
        .map(|z| z.soubor)
}

/// Mapa značek. Jména .exe malými písmeny; `*` na konci = předpona.
/// Podpisy jsou jádra jmen (`jadro_jmena`), složky viz `v_obvykle_slozce`.
pub const ZNACKY: &[Znacka] = &[
    // ── Prohlížeče ──
    z(
        "google-chrome",
        &["chrome.exe", "chrome_proxy.exe"],
        &["google"],
        &["pf:Google\\Chrome"],
    ),
    z("chromium", &["chromium.exe"], &[], &["pf:Chromium"]),
    z(
        "firefox",
        &["firefox.exe"],
        &["mozilla"],
        &["pf:Mozilla Firefox"],
    ),
    z(
        "microsoft-edge",
        &["msedge.exe", "msedgewebview2.exe"],
        &["microsoft"],
        &[
            "pf:Microsoft\\Edge",
            "pf:Microsoft\\EdgeWebView",
            "pf:Microsoft\\EdgeCore",
        ],
    ),
    z(
        "brave",
        &["brave.exe"],
        &["brave software"],
        &["pf:BraveSoftware"],
    ),
    z(
        "opera",
        &["opera.exe", "opera_gx_splash.exe"],
        &["opera norway"],
        &["pf:Opera"],
    ),
    z(
        "vivaldi",
        &["vivaldi.exe"],
        &["vivaldi technologies"],
        &["pf:Vivaldi"],
    ),
    z("librewolf", &["librewolf.exe"], &[], &["pf:LibreWolf"]),
    z("zen-browser", &["zen.exe"], &[], &["pf:Zen Browser"]),
    z(
        "duckduckgo",
        &["duckduckgo.exe"],
        &["duck duck go", "duckduckgo"],
        &[],
    ),
    // ── Komunikace ──
    z(
        "discord",
        &["discord.exe", "discordcanary.exe", "discordptb.exe"],
        &["discord"],
        &[],
    ),
    z(
        "slack",
        &["slack.exe"],
        &["slack technologies"],
        &["pf:Slack"],
    ),
    z(
        "microsoft-teams",
        &["ms-teams.exe", "teams.exe"],
        &["microsoft"],
        &["pf:Microsoft\\Teams"],
    ),
    z("telegram", &["telegram.exe"], &["telegram"], &[]),
    z("whatsapp", &["whatsapp.exe"], &["whatsapp"], &[]),
    z("signal", &["signal.exe"], &["signal messenger"], &[]),
    z(
        "skype",
        &["skype.exe"],
        &["microsoft", "skype software"],
        &["pf:Microsoft\\Skype for Desktop"],
    ),
    z(
        "zoom",
        &["zoom.exe"],
        &["zoom video communications", "zoom communications"],
        &["pf:Zoom"],
    ),
    z("element", &["element.exe"], &["new vector", "element"], &[]),
    z("viber", &["viber.exe"], &["viber media"], &[]),
    z(
        "facebook-messenger",
        &["messenger.exe"],
        &["meta platforms", "facebook"],
        &[],
    ),
    z(
        "teamspeak",
        &[
            "ts3client_win64.exe",
            "ts3client_win32.exe",
            "teamspeak.exe",
        ],
        &["teamspeak systems"],
        &["pf:TeamSpeak*"],
    ),
    z("mumble", &["mumble.exe"], &[], &["pf:Mumble"]),
    z(
        "wechat",
        &["wechat.exe", "weixin.exe"],
        &["tencent technology shenzhen"],
        &["pf:Tencent"],
    ),
    z(
        "qq",
        &["qq.exe"],
        &["tencent technology shenzhen"],
        &["pf:Tencent"],
    ),
    z("zulip", &["zulip.exe"], &["kandra labs"], &[]),
    // ── Hry a obchody ──
    z(
        "steam",
        &[
            "steam.exe",
            "steamwebhelper.exe",
            "steamservice.exe",
            "gameoverlayui.exe",
        ],
        &["valve"],
        &["pf:Steam"],
    ),
    z(
        "epic-games-light",
        &[
            "epicgameslauncher.exe",
            "epicwebhelper.exe",
            "epiconlineservices.exe",
            "epiconlineserviceshost.exe",
        ],
        &["epic games"],
        &["pf:Epic Games"],
    ),
    z(
        "electronic-arts",
        &[
            "eadesktop.exe",
            "ealauncher.exe",
            "eabackgroundservice.exe",
            "ealocalhostsvc.exe",
        ],
        &["electronic arts"],
        &["pf:Electronic Arts"],
    ),
    z(
        "origin",
        &["origin.exe", "originwebhelperservice.exe"],
        &["electronic arts"],
        &["pf:Origin"],
    ),
    z(
        "riot",
        &[
            "riotclientservices.exe",
            "riotclientux.exe",
            "riotclientuxrender.exe",
            "riotclientcrashhandler.exe",
        ],
        &["riot games"],
        &["pf:Riot Games"],
    ),
    z(
        "league-of-legends-icon",
        &[
            "leagueclient.exe",
            "leagueclientux.exe",
            "leagueclientuxrender.exe",
            "league of legends.exe",
        ],
        &["riot games"],
        &["pf:Riot Games\\League of Legends"],
    ),
    z(
        "valorant-icon",
        &["valorant.exe", "valorant-win64-shipping.exe"],
        &["riot games"],
        &["pf:Riot Games\\VALORANT"],
    ),
    z(
        "roblox-icon-light",
        &[
            "robloxplayerbeta.exe",
            "robloxstudiobeta.exe",
            "robloxplayerlauncher.exe",
        ],
        &["roblox"],
        &[],
    ),
    z(
        "rocket-league-icon",
        &["rocketleague.exe"],
        &["epic games", "psyonix"],
        &["pf:Epic Games\\rocketleague"],
    ),
    z("dota-2-icon", &["dota2.exe"], &["valve"], &[]),
    z(
        "apex-legends-icon-light",
        &["r5apex.exe", "r5apex_dx12.exe"],
        &["electronic arts", "respawn entertainment"],
        &[
            "pf:EA Games\\Apex*",
            "pf:Electronic Arts\\EA Desktop\\Apex*",
        ],
    ),
    z(
        "overwatch-2-icon",
        &["overwatch.exe"],
        &["blizzard entertainment"],
        &["pf:Overwatch"],
    ),
    z(
        "marvel-rivals",
        &["marvel-win64-shipping.exe", "marvelrivals_launcher.exe"],
        &["netease"],
        &[],
    ),
    z(
        "warframe-icon",
        &["warframe.x64.exe"],
        &["digital extremes"],
        &[],
    ),
    z(
        "cities-skylines-ii-icon-light",
        &["cities2.exe"],
        &["paradox interactive"],
        &[],
    ),
    z("osu", &["osu!.exe"], &["ppy"], &[]),
    z(
        "modrinth",
        &["modrinth app.exe", "modrinthapp.exe"],
        &["modrinth"],
        &["pf:Modrinth App"],
    ),
    z(
        "xbox",
        &["xboxpcapp.exe", "xboxapp.exe", "xboxpcappft.exe"],
        &["microsoft"],
        &[],
    ),
    z(
        "unity-dark",
        &["unity.exe", "unity hub.exe"],
        &["unity technologies"],
        &["pf:Unity*"],
    ),
    z(
        "unreal-engine-dark",
        &["unrealeditor.exe", "ue4editor.exe"],
        &["epic games"],
        &["pf:Epic Games\\UE_*"],
    ),
    z(
        "godot",
        &["godot.exe", "godot_v*"],
        &["godot foundation"],
        &[],
    ),
    // ── Grafika a periferie ──
    z(
        "nvidia",
        &[
            "nvcontainer.exe",
            "nvidia app.exe",
            "nvidia share.exe",
            "nvcplui.exe",
            "nvdisplay.container.exe",
            "nvidia overlay.exe",
            "nvidia web helper.exe",
            "nvsphelper64.exe",
            "nvbroadcast.exe",
        ],
        &["nvidia"],
        &["pf:NVIDIA Corporation", "pf:NVIDIA"],
    ),
    z(
        "amd-light",
        &[
            "radeonsoftware.exe",
            "amdrsserv.exe",
            "amdow.exe",
            "cncmd.exe",
            "amdrssrcext.exe",
            "atieclxx.exe",
            "amdfendrsr.exe",
        ],
        &["advanced micro devices"],
        &["pf:AMD"],
    ),
    z(
        "logitech-light",
        &[
            "lghub.exe",
            "lghub_agent.exe",
            "lghub_system_tray.exe",
            "lghub_updater.exe",
            "lcore.exe",
            "logioptionsplus.exe",
            "logioptionsplus_agent.exe",
        ],
        &["logitech", "logitech europe"],
        &["pf:LGHUB", "pf:Logitech*", "pf:Logi"],
    ),
    z(
        "msi",
        &[
            "msi.centralserver.exe",
            "msi center.exe",
            "msi_central_service.exe",
            "dragoncenter.exe",
            "msiafterburner.exe",
        ],
        &["micro star international"],
        &["pf:MSI*"],
    ),
    z(
        "asus-rog",
        &[
            "armourycrate.exe",
            "armourycrate.service.exe",
            "armourycrate.usersessionhelper.exe",
            "armourysocketserver.exe",
        ],
        &["asustek computer"],
        &["pf:ASUS"],
    ),
    z(
        "dell",
        &[
            "supportassist.exe",
            "supportassistagent.exe",
            "dell.techhub.exe",
        ],
        &["dell", "dell technologies"],
        &["pf:Dell"],
    ),
    z(
        "elgato-wave-link",
        &["wavelink.exe", "wavelinkse.exe"],
        &["corsair memory", "elgato systems"],
        &["pf:Elgato"],
    ),
    // ── Vývoj ──
    z(
        "visual-studio-code",
        &["code.exe", "code - insiders.exe"],
        &["microsoft"],
        &["pf:Microsoft VS Code*"],
    ),
    z(
        "visual-studio-2022",
        &["devenv.exe"],
        &["microsoft"],
        &["pf:Microsoft Visual Studio"],
    ),
    z(
        "intellij",
        &["idea64.exe", "idea.exe"],
        &["jetbrains"],
        &["pf:JetBrains"],
    ),
    z(
        "datagrip",
        &["datagrip64.exe"],
        &["jetbrains"],
        &["pf:JetBrains"],
    ),
    z(
        "jetbrains-toolbox",
        &["jetbrains-toolbox.exe"],
        &["jetbrains"],
        &[],
    ),
    z(
        "android",
        &["studio64.exe"],
        &["google"],
        &["pf:Android\\Android Studio"],
    ),
    z(
        "git",
        &[
            "git.exe",
            "git-bash.exe",
            "git-cmd.exe",
            "git-remote-https.exe",
            "git-credential-manager.exe",
        ],
        &["johannes schindelin"],
        &["pf:Git"],
    ),
    z(
        "github-light",
        &["githubdesktop.exe", "gh.exe"],
        &["github"],
        &["pf:GitHub CLI"],
    ),
    z(
        "docker-light",
        &[
            "docker desktop.exe",
            "com.docker.backend.exe",
            "com.docker.build.exe",
            "com.docker.service",
            "dockerd.exe",
            "docker.exe",
        ],
        &["docker"],
        &["pf:Docker"],
    ),
    z(
        "podman",
        &["podman.exe", "podman desktop.exe"],
        &["red hat"],
        &["pf:RedHat\\Podman"],
    ),
    z("postman", &["postman.exe"], &["postman"], &[]),
    z(
        "sublime-merge",
        &["sublime_merge.exe"],
        &["sublime hq"],
        &["pf:Sublime Merge"],
    ),
    z("neovim", &["nvim.exe", "nvim-qt.exe"], &[], &["pf:Neovim"]),
    z("vim", &["gvim.exe", "vim.exe"], &[], &["pf:Vim"]),
    z(
        "nodejs",
        &["node.exe"],
        &["openjs foundation", "node js foundation"],
        &["pf:nodejs"],
    ),
    z(
        "python",
        &["python.exe", "pythonw.exe", "py.exe", "pyw.exe"],
        &["python software foundation"],
        &["pf:Python*"],
    ),
    z(
        "golang",
        &["go.exe", "gopls.exe", "gofmt.exe"],
        &["google"],
        &["pf:Go"],
    ),
    z(
        "java",
        &["java.exe", "javaw.exe"],
        &["oracle america", "eclipse foundation", "microsoft"],
        &[
            "pf:Java",
            "pf:Eclipse Adoptium",
            "pf:Microsoft\\jdk*",
            "pf:Zulu",
        ],
    ),
    z(
        "dotnet-dark",
        &["dotnet.exe"],
        &["microsoft"],
        &["pf:dotnet"],
    ),
    z(
        "powershell",
        &["pwsh.exe"],
        &["microsoft"],
        &["pf:PowerShell"],
    ),
    z(
        "cyberduck",
        &["cyberduck.exe"],
        &["iterate"],
        &["pf:Cyberduck"],
    ),
    z(
        "mongodb",
        &["mongod.exe", "mongodbcompass.exe", "mongos.exe"],
        &["mongodb"],
        &["pf:MongoDB"],
    ),
    z(
        "mysql",
        &["mysqld.exe", "mysqlworkbench.exe"],
        &["oracle america"],
        &["pf:MySQL"],
    ),
    z(
        "postgresql",
        &["postgres.exe", "pgadmin4.exe", "pg_ctl.exe"],
        &["enterprisedb"],
        &["pf:PostgreSQL", "pf:pgAdmin 4"],
    ),
    z(
        "blender",
        &["blender.exe", "blender-launcher.exe"],
        &["blender foundation"],
        &["pf:Blender Foundation"],
    ),
    // ── AI ──
    z("claude-ai", &["claude.exe"], &["anthropic"], &[]),
    z("chatgpt", &["chatgpt.exe"], &["openai", "openai opco"], &[]),
    z("perplexity", &["perplexity.exe"], &["perplexity ai"], &[]),
    z(
        "ollama-dark",
        &["ollama.exe", "ollama app.exe"],
        &["ollama"],
        &[],
    ),
    z(
        "anything-llm",
        &["anythingllm.exe", "anythingllmdesktop.exe"],
        &["mintplex labs"],
        &[],
    ),
    z(
        "microsoft-copilot",
        &["copilot.exe", "microsoft.copilot.exe"],
        &["microsoft"],
        &[],
    ),
    // ── Kancelář a poznámky ──
    z(
        "microsoft-word",
        &["winword.exe"],
        &["microsoft"],
        &["pf:Microsoft Office"],
    ),
    z(
        "microsoft-excel",
        &["excel.exe"],
        &["microsoft"],
        &["pf:Microsoft Office"],
    ),
    z(
        "microsoft-powerpoint",
        &["powerpnt.exe"],
        &["microsoft"],
        &["pf:Microsoft Office"],
    ),
    z(
        "microsoft-outlook-dark",
        &["outlook.exe", "olk.exe"],
        &["microsoft"],
        &["pf:Microsoft Office"],
    ),
    z(
        "microsoft-onenote",
        &["onenote.exe", "onenotem.exe"],
        &["microsoft"],
        &["pf:Microsoft Office"],
    ),
    z(
        "microsoft-access",
        &["msaccess.exe"],
        &["microsoft"],
        &["pf:Microsoft Office"],
    ),
    z(
        "microsoft-office",
        &[
            "officeclicktorun.exe",
            "officec2rclient.exe",
            "msoia.exe",
            "msosync.exe",
        ],
        &["microsoft"],
        &[
            "pf:Microsoft Office",
            "pf:Common Files\\microsoft shared\\ClickToRun",
        ],
    ),
    z(
        "microsoft-onedrive",
        &[
            "onedrive.exe",
            "onedrivestandaloneupdater.exe",
            "filecoauth.exe",
        ],
        &["microsoft"],
        &["pf:Microsoft OneDrive"],
    ),
    z(
        "libreoffice-light",
        &[
            "soffice.exe",
            "soffice.bin",
            "swriter.exe",
            "scalc.exe",
            "simpress.exe",
            "sdraw.exe",
        ],
        &["the document foundation"],
        &["pf:LibreOffice"],
    ),
    z(
        "onlyoffice",
        &["documenteditor.exe", "editors.exe"],
        &["ascensio system"],
        &["pf:ONLYOFFICE"],
    ),
    z("notion-light", &["notion.exe"], &["notion labs"], &[]),
    z(
        "obsidian",
        &["obsidian.exe"],
        &["dynalist", "obsidian md"],
        &[],
    ),
    z(
        "evernote",
        &["evernote.exe"],
        &["evernote"],
        &["pf:Evernote"],
    ),
    z("joplin", &["joplin.exe"], &[], &["pf:Joplin"]),
    z("todoist", &["todoist.exe"], &["doist"], &[]),
    z("clickup", &["clickup.exe"], &["clickup"], &[]),
    z("linear-dark", &["linear.exe"], &["linear orbit"], &[]),
    z("figma", &["figma.exe", "figma_agent.exe"], &["figma"], &[]),
    z("anytype", &["anytype.exe"], &["any association"], &[]),
    z(
        "standard-notes",
        &["standard notes.exe"],
        &["standard notes"],
        &[],
    ),
    z("capacities-dark", &["capacities.exe"], &["capacities"], &[]),
    z("deepl", &["deepl.exe"], &["deepl"], &[]),
    z(
        "foxit-icon",
        &[
            "foxitpdfreader.exe",
            "foxitpdfeditor.exe",
            "foxitreader.exe",
        ],
        &["foxit software"],
        &["pf:Foxit Software"],
    ),
    // ── Cloud a hesla ──
    z(
        "google-drive",
        &["googledrivefs.exe"],
        &["google"],
        &["pf:Google\\Drive File Stream"],
    ),
    z(
        "google",
        &[
            "googleupdate.exe",
            "googlecrashhandler.exe",
            "googlecrashhandler64.exe",
            "updater.exe",
        ],
        &["google"],
        &["pf:Google\\Update", "pf:Google\\GoogleUpdater"],
    ),
    z(
        "dropbox",
        &["dropbox.exe", "dropboxupdate.exe"],
        &["dropbox"],
        &["pf:Dropbox"],
    ),
    z("mega-nz", &["megasync.exe"], &["mega"], &[]),
    z(
        "nextcloud-blue",
        &["nextcloud.exe"],
        &["nextcloud"],
        &["pf:Nextcloud"],
    ),
    z(
        "syncthing",
        &["syncthing.exe", "syncthingtray.exe"],
        &[],
        &["pf:Syncthing"],
    ),
    z(
        "proton-drive",
        &["proton drive.exe", "protondrive.exe"],
        &["proton"],
        &["pf:Proton\\Drive"],
    ),
    z(
        "proton-mail",
        &["proton mail.exe", "protonmail.exe"],
        &["proton"],
        &[],
    ),
    z(
        "proton-pass",
        &["proton pass.exe", "protonpass.exe"],
        &["proton"],
        &[],
    ),
    z(
        "proton-vpn",
        &[
            "protonvpn.exe",
            "protonvpn.client.exe",
            "protonvpnservice.exe",
            "protonvpn.wireguardservice.exe",
        ],
        &["proton", "proton technologies"],
        &["pf:Proton\\VPN", "pf:Proton Technologies", "pf:Proton"],
    ),
    z(
        "bitwarden",
        &["bitwarden.exe"],
        &["bitwarden"],
        &["pf:Bitwarden"],
    ),
    z(
        "1password",
        &["1password.exe", "1password-browsersupport.exe"],
        &["agilebits"],
        &["pf:1Password"],
    ),
    z(
        "keepassxc",
        &["keepassxc.exe"],
        &["droidmonkey apps"],
        &["pf:KeePassXC"],
    ),
    z(
        "keepass",
        &["keepass.exe"],
        &["dominik reichl"],
        &["pf:KeePass*"],
    ),
    z(
        "lastpass",
        &["lastpass.exe"],
        &["lastpass us", "logmein"],
        &["pf:LastPass"],
    ),
    z(
        "keeper-security",
        &["keeperpasswordmanager.exe", "keeper password manager.exe"],
        &["keeper security"],
        &[],
    ),
    z(
        "cryptomator",
        &["cryptomator.exe"],
        &["skymatic"],
        &["pf:Cryptomator"],
    ),
    // ── Hudba a video ──
    z("spotify", &["spotify.exe"], &["spotify"], &[]),
    z(
        "audacity",
        &["audacity.exe"],
        &["muse group", "muse cy"],
        &["pf:Audacity"],
    ),
    z(
        "apple-music",
        &["itunes.exe", "applemusic.exe"],
        &["apple"],
        &["pf:iTunes"],
    ),
    z("tidal-dark", &["tidal.exe"], &["tidal music"], &[]),
    z("deezer", &["deezer.exe"], &["deezer"], &[]),
    z(
        "plex",
        &[
            "plex.exe",
            "plex media server.exe",
            "plexamp.exe",
            "plex htpc.exe",
        ],
        &["plex"],
        &["pf:Plex"],
    ),
    z(
        "jellyfin",
        &[
            "jellyfin.exe",
            "jellyfinmediaplayer.exe",
            "jellyfin media player.exe",
        ],
        &[],
        &["pf:Jellyfin"],
    ),
    z("kodi", &["kodi.exe"], &["xbmc foundation"], &["pf:Kodi"]),
    z(
        "stremio",
        &["stremio.exe", "stremio-runtime.exe", "stremio-shell-ng.exe"],
        &["smart code"],
        &[],
    ),
    z("handbrake", &["handbrake.exe"], &[], &["pf:HandBrake"]),
    // ── Nástroje ──
    z(
        "7zip",
        &["7zfm.exe", "7zg.exe", "7z.exe"],
        &["igor pavlov"],
        &["pf:7-Zip"],
    ),
    z(
        "qbittorrent",
        &["qbittorrent.exe"],
        &[],
        &["pf:qBittorrent"],
    ),
    z(
        "transmission",
        &["transmission-qt.exe", "transmission-daemon.exe"],
        &[],
        &["pf:Transmission"],
    ),
    z(
        "deluge",
        &["deluge.exe", "deluged.exe"],
        &[],
        &["pf:Deluge"],
    ),
    z(
        "filezilla",
        &["filezilla.exe"],
        &["tim kosse"],
        &["pf:FileZilla FTP Client"],
    ),
    z(
        "putty",
        &["putty.exe", "pageant.exe", "plink.exe"],
        &["simon tatham"],
        &["pf:PuTTY"],
    ),
    z(
        "anydesk",
        &["anydesk.exe"],
        &["anydesk software", "philandro software"],
        &["pf:AnyDesk"],
    ),
    z(
        "rustdesk",
        &["rustdesk.exe"],
        &["purslane"],
        &["pf:RustDesk"],
    ),
    z("sunshine", &["sunshine.exe"], &[], &["pf:Sunshine"]),
    z(
        "virtualbox",
        &[
            "virtualbox.exe",
            "virtualboxvm.exe",
            "vboxsvc.exe",
            "vboxheadless.exe",
            "vboxsds.exe",
        ],
        &["oracle america", "oracle"],
        &["pf:Oracle\\VirtualBox"],
    ),
    z(
        "vmware-workstation",
        &[
            "vmware.exe",
            "vmware-vmx.exe",
            "vmware-authd.exe",
            "vmware-tray.exe",
        ],
        &["vmware", "broadcom"],
        &["pf:VMware"],
    ),
    z("windirstat", &["windirstat.exe"], &[], &["pf:WinDirStat"]),
    z(
        "treesize",
        &["treesize.exe", "treesizefree.exe"],
        &["jam software"],
        &["pf:JAM Software"],
    ),
    z("balena-etcher", &["balenaetcher.exe"], &["balena"], &[]),
    z(
        "avg",
        &["avgui.exe", "avgsvc.exe"],
        &["avg technologies usa", "avast software", "gen digital"],
        &["pf:AVG"],
    ),
    z(
        "thunderbird",
        &["thunderbird.exe"],
        &["mozilla"],
        &["pf:Mozilla Thunderbird"],
    ),
    // ── VPN a síť ──
    z(
        "wireguard",
        &["wireguard.exe"],
        &["wireguard"],
        &["pf:WireGuard"],
    ),
    z(
        "openvpn",
        &[
            "openvpn.exe",
            "openvpn-gui.exe",
            "openvpnserv.exe",
            "openvpnconnect.exe",
        ],
        &["openvpn"],
        &["pf:OpenVPN*"],
    ),
    z(
        "tailscale-light",
        &["tailscale-ipn.exe", "tailscaled.exe", "tailscale.exe"],
        &["tailscale"],
        &["pf:Tailscale"],
    ),
    z(
        "zerotier-light",
        &[
            "zerotier_desktop_ui.exe",
            "zerotier-one_x64.exe",
            "zerotier-one_x86.exe",
        ],
        &["zerotier"],
        &["pf:ZeroTier"],
    ),
    z(
        "nordvpn",
        &[
            "nordvpn.exe",
            "nordvpn-service.exe",
            "nordupdateservice.exe",
        ],
        &["nordvpn", "nord security", "tefincom"],
        &["pf:NordVPN", "pf:NordSecurity"],
    ),
    z(
        "expressvpn",
        &[
            "expressvpn.exe",
            "expressvpnd.exe",
            "expressvpn.systemservice.exe",
        ],
        &["expressvpn", "express vpn international"],
        &["pf:ExpressVPN"],
    ),
    z(
        "mullvad-vpn",
        &["mullvad vpn.exe", "mullvad-daemon.exe"],
        &["mullvad vpn"],
        &["pf:Mullvad VPN"],
    ),
    z(
        "surfshark",
        &["surfshark.exe", "surfshark.service.exe"],
        &["surfshark"],
        &["pf:Surfshark"],
    ),
    z(
        "private-internet-access",
        &["pia-client.exe", "pia-service.exe"],
        &["private internet access"],
        &["pf:Private Internet Access"],
    ),
    z(
        "cloudflare",
        &["warp-svc.exe", "cloudflare warp.exe", "cloudflared.exe"],
        &["cloudflare"],
        &["pf:Cloudflare"],
    ),
];

// ── Logo balíčku (MSIX/AppX) ────────────────────────────────────────

/// Logo balíčku, do kterého .exe patří: kořen balíčku se hledá nanejvýš
/// pár úrovní nad .exe, z jeho AppxManifest.xml se vezme logo aplikace
/// s tímhle .exe a z MRT variant ta nejvhodnější. Výpis složky
/// WindowsApps uživatel nesmí, ale do složky SVÉHO balíčku vidí — a nic
/// víc se tu nečte.
///
/// Manifest se čte JEN z ověřeného kořene balíčku (`koren_balicku`).
/// AppxManifest.xml položený vedle .exe ve Stažených (rozbalený zip) by
/// jinak určoval, co se otevře — a jeho logo může mířit kamkoli.
fn logo_balicku(cesta: &str, k: &Koreny) -> Option<win_sys::icon::IconRgba> {
    let exe = Path::new(cesta);
    let mut dir = exe.parent();
    for _ in 0..6 {
        let d = dir?;
        if !koren_balicku(d, k) {
            dir = d.parent();
            continue;
        }
        let manifest = d.join("AppxManifest.xml");
        let meta = std::fs::metadata(&manifest).ok()?;
        // Manifest má jednotky až desítky kB; víc je podezřelé.
        if !meta.is_file() || meta.len() > 1_000_000 {
            return None;
        }
        let xml = std::fs::read_to_string(&manifest).ok()?;
        let rel = exe.strip_prefix(d).ok()?.to_string_lossy().to_string();
        let (slozka, jmeno) = slozka_loga(d, &logo_z_manifestu(&xml, &rel)?)?;
        let soubory: Vec<String> = std::fs::read_dir(&slozka)
            .ok()?
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .take(4000)
            .collect();
        let vybrany = vyber_variantu(&jmeno, &soubory)?;
        return win_sys::wic::decode(&slozka.join(vybrany).to_string_lossy());
    }
    None
}

/// Složka a jméno souboru loga z manifestu, uvnitř kořene balíčku `d`.
/// Cesta z manifestu nesmí vést ven z balíčku: jen obyčejná jména
/// složek. `..`, kořen (`\Users\…`) i UNC (`\\server\share\…`) pryč —
/// `Path::join` s absolutní cestou základ zahodí a `read_dir` na UNC by
/// serveru poslal přihlašovací údaje uživatele.
fn slozka_loga(d: &Path, logo: &str) -> Option<(PathBuf, String)> {
    let logo = logo.trim().replace('/', "\\");
    let (slozka_rel, jmeno) = logo.rsplit_once('\\').unwrap_or(("", &logo));
    let rel = Path::new(slozka_rel);
    if logo.contains(':')
        || logo.starts_with('\\')
        || jmeno.is_empty()
        || !rel
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        return None;
    }
    let slozka = d.join(rel);
    slozka.starts_with(d).then(|| (slozka, jmeno.to_string()))
}

/// Je složka kořen skutečného balíčku? Buď ji Windows vede jako
/// instalační složku zaregistrovaného balíčku (jméno složky = plné
/// jméno balíčku a `GetPackagePathByFullName` vrátí právě ji — platí pro
/// WindowsApps na kterémkoli disku), nebo je to systémová aplikace
/// pod složkou Windows (SystemApps, ImmersiveControlPanel), kam smí
/// psát jen správce.
fn koren_balicku(d: &Path, k: &Koreny) -> bool {
    let d_lc = d.to_string_lossy().trim_end_matches('\\').to_lowercase();
    if let Some(w) = k.windir.as_deref() {
        let systemova = d_lc
            .strip_prefix(&format!("{w}\\systemapps\\"))
            .is_some_and(|z| !z.is_empty() && !z.contains('\\'))
            || d_lc == format!("{w}\\immersivecontrolpanel");
        if systemova {
            return true;
        }
    }
    let Some(jmeno) = d.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    // Name_verze_arch_res_publisherId — čtyři podtržítka; jiné složky
    // se systému ani nedotazují.
    jmeno.matches('_').count() == 4
        && win_sys::msix::package_path(jmeno)
            .is_some_and(|p| p.trim_end_matches('\\').to_lowercase() == d_lc)
}

/// Hodnota atributu `jmeno="…"` v textu značky (bez XML knihovny —
/// manifest je jednoduchý a čte se z něj pár atributů).
fn atribut(znacka: &str, jmeno: &str) -> Option<String> {
    let mut od = 0;
    while let Some(i) = znacka[od..].find(jmeno) {
        let zac = od + i;
        let pred_ok = zac == 0
            || znacka[..zac]
                .chars()
                .last()
                .is_some_and(|c| c.is_whitespace());
        let zbytek = znacka[zac + jmeno.len()..].trim_start();
        if pred_ok {
            if let Some(z) = zbytek.strip_prefix('=') {
                let z = z.trim_start();
                let uvoz = z.chars().next()?;
                if uvoz == '"' || uvoz == '\'' {
                    let telo = &z[1..];
                    let konec = telo.find(uvoz)?;
                    return Some(telo[..konec].to_string());
                }
            }
        }
        od = zac + jmeno.len();
    }
    None
}

/// Úvodní značka elementu s lokálním jménem `jmeno` (s prefixem jmenného
/// prostoru i bez něj) v `text`; vrací její text bez `<` a `>`.
fn znacky<'a>(text: &'a str, jmeno: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut od = 0;
    while let Some(i) = text[od..].find('<') {
        let zac = od + i + 1;
        let Some(konec) = text[zac..].find('>') else {
            break;
        };
        let telo = &text[zac..zac + konec];
        let nazev = telo
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("");
        let lokalni = nazev.rsplit(':').next().unwrap_or(nazev);
        if lokalni == jmeno {
            out.push(telo);
        }
        od = zac + konec + 1;
    }
    out
}

/// Logo aplikace z AppxManifest.xml. `exe_rel` je cesta .exe vůči
/// kořeni balíčku. Přednost má aplikace s tímhle Executable, pak první
/// aplikace s logem, nakonec `<Logo>` balíčku. Pořadí atributů: malá
/// dlaždice (44×44, ze seznamu aplikací) → 150×150 → staré SmallLogo.
pub fn logo_z_manifestu(xml: &str, exe_rel: &str) -> Option<String> {
    let chci = exe_rel.replace('/', "\\").to_lowercase();
    // Rozdělit podle začátků <Application …> (ne <Applications>).
    let mut aplikace: Vec<(Option<String>, &str)> = Vec::new();
    let mut od = 0;
    let mut zacatky = Vec::new();
    while let Some(i) = xml[od..].find("<Application") {
        let zac = od + i;
        let za = xml[zac + "<Application".len()..].chars().next();
        if za.is_some_and(|c| c.is_whitespace() || c == '>') {
            zacatky.push(zac);
        }
        od = zac + 1;
    }
    for (n, &zac) in zacatky.iter().enumerate() {
        let kon = zacatky.get(n + 1).copied().unwrap_or(xml.len());
        let usek = &xml[zac..kon];
        let uvod_konec = usek.find('>').unwrap_or(usek.len());
        let exe = atribut(&usek[..uvod_konec], "Executable");
        aplikace.push((exe, usek));
    }
    let logo_v = |usek: &str| {
        znacky(usek, "VisualElements").into_iter().find_map(|t| {
            ["Square44x44Logo", "Square150x150Logo", "SmallLogo", "Logo"]
                .iter()
                .find_map(|a| atribut(t, a))
                .filter(|s| !s.trim().is_empty())
        })
    };
    let presna = aplikace.iter().find(|(e, _)| {
        e.as_deref()
            .is_some_and(|e| e.replace('/', "\\").to_lowercase() == chci)
    });
    if let Some(l) = presna.and_then(|(_, u)| logo_v(u)) {
        return Some(l);
    }
    if let Some(l) = aplikace.iter().find_map(|(_, u)| logo_v(u)) {
        return Some(l);
    }
    // <Logo>Assets\StoreLogo.png</Logo> ve vlastnostech balíčku.
    let i = xml.find("<Logo>")? + "<Logo>".len();
    let k = xml[i..].find("</Logo>")?;
    Some(xml[i..i + k].trim().to_string()).filter(|s| !s.is_empty())
}

/// Z MRT variant loga vybere tu nejvhodnější pro ikonu v seznamu.
/// Manifest jmenuje `Square44x44Logo.png`, na disku ale bývají jen
/// `Square44x44Logo.targetsize-48_altform-unplated.png`,
/// `….scale-200.png` a podobně. Pořadí: targetsize bez podkladu (čistá
/// ikona) nejblíž 48 px → targetsize s podkladem → scale nejblíž 200 →
/// soubor přesně podle manifestu. Kontrastní a světlé varianty (pro
/// světlý hlavní panel) se přeskočí — UI je tmavé.
pub fn vyber_variantu(jmeno: &str, soubory: &[String]) -> Option<String> {
    let jmeno_lc = jmeno.to_lowercase();
    let (kmen, pripona) = jmeno_lc.rsplit_once('.')?;
    let mut nejlepsi: Option<(u32, &String)> = None;
    for s in soubory {
        let lc = s.to_lowercase();
        let skore = if lc == jmeno_lc {
            3000
        } else {
            let Some(stred) = lc
                .strip_prefix(kmen)
                .and_then(|z| z.strip_prefix('.'))
                .and_then(|z| z.strip_suffix(pripona))
                .and_then(|z| z.strip_suffix('.'))
            else {
                continue;
            };
            let mut ts = None;
            let mut sc = None;
            let mut bez_podkladu = false;
            let mut vynechat = false;
            for q in stred.split('_') {
                if let Some(n) = q.strip_prefix("targetsize-") {
                    ts = n.parse::<u32>().ok();
                } else if let Some(n) = q.strip_prefix("scale-") {
                    sc = n.parse::<u32>().ok();
                } else if q == "altform-unplated" {
                    bez_podkladu = true;
                } else if q.starts_with("contrast-")
                    || q == "altform-lightunplated"
                    || q == "theme-light"
                {
                    vynechat = true;
                }
            }
            if vynechat {
                continue;
            }
            match (ts, sc) {
                (Some(n), _) => (if bez_podkladu { 0 } else { 500 }) + n.abs_diff(48),
                (None, Some(n)) => 1000 + n.abs_diff(200),
                _ => 2500,
            }
        };
        if nejlepsi.is_none_or(|(b, _)| skore < b) {
            nejlepsi = Some((skore, s));
        }
    }
    nejlepsi.map(|(_, s)| s.clone())
}

// ── Odinstalační registr (DisplayIcon) ──────────────────────────────

struct ArpZaznam {
    /// Složka instalace malými písmeny, s koncovým lomítkem.
    slozka: String,
    /// DisplayIcon tak, jak je v registru (`cesta[,index]`).
    ikona: String,
    /// Složka-sbírka: leží v ní instalace JINÉHO záznamu (D:\hry, kam
    /// Minecraft Launcher dal InstallLocation a vedle jsou další hry).
    /// Takový záznam platí jen pro .exe přímo v té složce — stejně jako
    /// `identity::mark_collection_dirs` ve službě.
    sbirka: bool,
}

type Index<T> = Mutex<Option<(Instant, Arc<Vec<T>>)>>;
static ARP: OnceLock<Index<ArpZaznam>> = OnceLock::new();
static ZASTUPCI: OnceLock<Index<(String, String)>> = OnceLock::new();

/// Index z cache, nebo nově postavený. Zámek se drží i po dobu stavby:
/// souběžné první dotazy (celá tabulka procesů najednou) tak na jednu
/// stavbu počkají, místo aby každý zvlášť prošel registr nebo rozložil
/// tisíce zástupců.
fn z_indexu<T>(bunka: &'static OnceLock<Index<T>>, postav: impl FnOnce() -> Vec<T>) -> Arc<Vec<T>> {
    let m = bunka.get_or_init(|| Mutex::new(None));
    // Otrávený zámek (panika při stavbě) jen znamená „index není" —
    // postaví se znovu.
    let mut g = m.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((kdy, v)) = g.as_ref() {
        if kdy.elapsed() < PLATNOST_INDEXU {
            return Arc::clone(v);
        }
    }
    let v = Arc::new(postav());
    *g = Some((Instant::now(), Arc::clone(&v)));
    v
}

/// Je složka tak obecná, že by do ní „patřilo" všechno (kořen disku,
/// Program Files, AppData, složka Windows)? Takový záznam by rozdal
/// jednu ikonu cizím programům.
fn obecna_slozka(slozka_lc: &str, k: &Koreny) -> bool {
    let s = slozka_lc.trim_end_matches('\\');
    let hloubka = s.split('\\').filter(|c| !c.is_empty()).count();
    if hloubka < 2 {
        return true;
    }
    if let Some(w) = k.windir.as_deref() {
        if s == w || s.starts_with(&format!("{w}\\")) {
            return true;
        }
    }
    let mut obecne: Vec<&str> = k.pf.iter().map(String::as_str).collect();
    obecne.extend(
        [&k.lad, &k.ad, &k.pd, &k.home]
            .into_iter()
            .flatten()
            .map(String::as_str),
    );
    if let Some(l) = k.lad.as_deref() {
        if s == format!("{l}\\programs") {
            return true;
        }
    }
    obecne.contains(&s) || s.ends_with("\\users")
}

fn postav_arp(k: &Koreny) -> Vec<ArpZaznam> {
    use win_sys::registry::{enum_subkeys, read_string, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    const VETVE: [&str; 2] = [
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
    ];
    let mut out = Vec::new();
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        for vetev in VETVE {
            for klic in enum_subkeys(root, vetev).into_iter().take(3000) {
                let cesta = format!(r"{vetev}\{klic}");
                let Some(ikona) = read_string(root, &cesta, "DisplayIcon")
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let instalace = read_string(root, &cesta, "InstallLocation")
                    .map(|s| s.trim().trim_matches('"').to_lowercase())
                    .filter(|s| !s.is_empty());
                // Bez InstallLocation stačí složka, ve které leží
                // DisplayIcon (bývá to hlavní .exe programu).
                let slozka = instalace.or_else(|| {
                    let soubor = ikona
                        .rsplit_once(',')
                        .filter(|(_, i)| i.trim().parse::<i32>().is_ok())
                        .map(|(p, _)| p)
                        .unwrap_or(&ikona);
                    let soubor = soubor.trim().trim_matches('"').to_lowercase();
                    soubor.rsplit_once('\\').map(|(d, _)| d.to_string())
                });
                let Some(slozka) = slozka else { continue };
                let slozka = format!("{}\\", slozka.trim_end_matches('\\'));
                if obecna_slozka(&slozka, k) {
                    continue;
                }
                out.push(ArpZaznam {
                    slozka,
                    ikona,
                    sbirka: false,
                });
            }
        }
    }
    oznac_sbirky(&mut out);
    out
}

/// Označí záznamy, v jejichž složce leží instalace jiného záznamu.
/// Složky končí lomítkem, takže `starts_with` porovnává po celých
/// komponentách; shodná složka (týž program v HKLM i WOW6432Node)
/// sbírku nedělá.
fn oznac_sbirky(zaznamy: &mut [ArpZaznam]) {
    let slozky: Vec<String> = zaznamy.iter().map(|z| z.slozka.clone()).collect();
    for z in zaznamy.iter_mut() {
        z.sbirka = slozky
            .iter()
            .any(|jina| jina.len() > z.slozka.len() && jina.starts_with(&z.slozka));
    }
}

/// DisplayIcon programu, v jehož instalační složce .exe leží (nejdelší
/// shoda — vnořené instalace mají přednost před nadřazenými).
fn arp_ikona(exe_lc: &str, k: &Koreny) -> Option<String> {
    let idx = z_indexu(&ARP, || postav_arp(k));
    arp_shoda(&idx, exe_lc).map(|z| z.ikona.clone())
}

/// Záznam, do jehož instalace .exe patří. Sbírka (`ArpZaznam::sbirka`)
/// jen pro .exe přímo ve své složce — pomocný .exe hry v D:\hry\Hra\
/// by jinak dostal ikonu Minecraft Launcheru.
fn arp_shoda<'a>(idx: &'a [ArpZaznam], exe_lc: &str) -> Option<&'a ArpZaznam> {
    let (slozka_exe, _) = exe_lc.rsplit_once('\\')?;
    idx.iter()
        .filter(|z| {
            exe_lc.starts_with(&z.slozka)
                && (!z.sbirka || z.slozka.trim_end_matches('\\') == slozka_exe)
        })
        .max_by_key(|z| z.slozka.len())
}

// ── Zástupci v nabídce Start ────────────────────────────────────────

fn postav_zastupce() -> Vec<(String, String)> {
    let mut koreny: Vec<PathBuf> = Vec::new();
    for (prom, pod) in [
        ("ProgramData", r"Microsoft\Windows\Start Menu\Programs"),
        ("APPDATA", r"Microsoft\Windows\Start Menu\Programs"),
    ] {
        if let Ok(b) = std::env::var(prom) {
            koreny.push(Path::new(&b).join(pod));
        }
    }
    let mut out = Vec::new();
    let mut zasobnik: Vec<(PathBuf, u8)> = koreny.into_iter().map(|k| (k, 0)).collect();
    let mut prohledano = 0usize;
    while let Some((d, hloubka)) = zasobnik.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            prohledano += 1;
            if prohledano > 3000 {
                return out;
            }
            let p = e.path();
            if p.is_dir() {
                if hloubka < 4 {
                    zasobnik.push((p, hloubka + 1));
                }
                continue;
            }
            if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
                continue;
            }
            let lnk = p.to_string_lossy().to_string();
            if let Some(cil) = win_sys::shortcut::resolve_lnk(&lnk) {
                out.push((cil.to_lowercase(), lnk));
            }
        }
    }
    out
}

/// Ikona ze zástupce, který na .exe míří, z jeho IconLocation — jen
/// když ukazuje JINAM než na .exe samotné (to už ikonu nedalo).
fn ikona_zastupce(exe_lc: &str) -> Option<win_sys::icon::IconRgba> {
    let idx = z_indexu(&ZASTUPCI, postav_zastupce);
    for (_, lnk) in idx.iter().filter(|(cil, _)| cil == exe_lc).take(3) {
        if let Some((ikona, i)) = win_sys::shortcut::lnk_icon_location(lnk) {
            let ikona_lc = ikona.trim().trim_matches('"').to_lowercase();
            if ikona_lc.is_empty() || ikona_lc == exe_lc {
                continue;
            }
            if let Some(r) = win_sys::icon::extract_spec(&format!("{ikona},{i}")) {
                return Some(r);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn koreny() -> Koreny {
        Koreny {
            pf: vec![r"c:\program files".into(), r"c:\program files (x86)".into()],
            lad: Some(r"c:\users\jan\appdata\local".into()),
            ad: Some(r"c:\users\jan\appdata\roaming".into()),
            pd: Some(r"c:\programdata".into()),
            home: Some(r"c:\users\jan".into()),
            windir: Some(r"c:\windows".into()),
        }
    }

    const BEZ_PODPISU: fn() -> Option<String> = || None;

    #[test]
    fn znacka_v_obvykle_slozce() {
        let k = koreny();
        let ch = r"c:\program files\google\chrome\application\chrome.exe";
        assert_eq!(znacka_pro(ch, &k, BEZ_PODPISU), Some("google-chrome"));
        let riot = r"c:\program files\riot games\league of legends\leagueclient.exe";
        assert_eq!(
            znacka_pro(riot, &k, BEZ_PODPISU),
            Some("league-of-legends-icon")
        );
        let ff = r"c:\program files (x86)\mozilla firefox\firefox.exe";
        assert_eq!(znacka_pro(ff, &k, BEZ_PODPISU), Some("firefox"));
    }

    #[test]
    fn slozka_kam_smi_psat_uzivatel_bez_podpisu_nestaci() {
        let k = koreny();
        // Každou z těchhle složek si běžný uživatel založí sám — bez
        // platného podpisu je to jen shoda jména.
        for cesta in [
            r"c:\users\jan\appdata\local\discord\app-1.0.9\discord.exe",
            r"c:\users\jan\downloads\steamapps\common\dota 2 beta\x\dota2.exe",
            r"d:\steamlibrary\steamapps\common\dota 2 beta\game\bin\win64\dota2.exe",
            r"c:\riot games\a\riotclientservices.exe",
            r"e:\riot games\valorant\valorant.exe",
            r"c:\programdata\zerotier\x\zerotier-one_x64.exe",
            r"c:\users\jan\.local\bin\claude.exe",
        ] {
            assert_eq!(znacka_pro(cesta, &k, BEZ_PODPISU), None, "{cesta}");
        }
        // S platným podpisem vydavatele ikonu dostanou kdekoli.
        let hra = r"d:\steamlibrary\steamapps\common\dota 2 beta\game\bin\win64\dota2.exe";
        assert_eq!(
            znacka_pro(hra, &k, || Some("Valve Corp.".into())),
            Some("dota-2-icon")
        );
    }

    #[test]
    fn podvrh_mimo_slozku_bez_podpisu_znacku_nedostane() {
        let k = koreny();
        let fake = r"c:\users\jan\downloads\discord.exe";
        assert_eq!(znacka_pro(fake, &k, BEZ_PODPISU), None);
        // Složka, která jen tak jmenuje (není pod obvyklým kořenem).
        let fake2 = r"c:\users\jan\downloads\discord\discord.exe";
        assert_eq!(znacka_pro(fake2, &k, BEZ_PODPISU), None);
        // Podpis s podobným, ale jiným jménem neprojde.
        let jiny = || Some("Discord Fan Club s.r.o.".to_string());
        assert_eq!(znacka_pro(fake, &k, jiny), None);
        // Jméno .exe mimo mapu nic nedostane ani s podpisem.
        let ms = || Some("Microsoft Corporation".to_string());
        assert_eq!(znacka_pro(r"c:\tools\notepad.exe", &k, ms), None);
        // Prázdná složka hry: exe přímo v common\ nestačí.
        let hra = r"d:\steamapps\common\dota2.exe";
        assert_eq!(znacka_pro(hra, &k, BEZ_PODPISU), None);
    }

    #[test]
    fn znacka_podle_platneho_podpisu() {
        let k = koreny();
        let jinde = r"d:\apps\discord.exe";
        assert_eq!(
            znacka_pro(jinde, &k, || Some("Discord Inc.".into())),
            Some("discord")
        );
        assert_eq!(
            znacka_pro(r"d:\x\claude.exe", &k, || Some("Anthropic, PBC".into())),
            Some("claude-ai")
        );
        assert_eq!(
            znacka_pro(r"e:\tg\telegram.exe", &k, || Some("Telegram FZ-LLC".into())),
            Some("telegram")
        );
        // Bez podpisových jmen v mapě se podpis ani nezjišťuje.
        let mut volano = false;
        let r = znacka_pro(r"d:\x\qbittorrent.exe", &k, || {
            volano = true;
            Some("qBittorrent".into())
        });
        assert_eq!(r, None);
        assert!(!volano);
    }

    #[test]
    fn jadro_jmena_odrizne_pravni_formu() {
        assert_eq!(jadro_jmena("Discord Inc."), "discord");
        assert_eq!(jadro_jmena("Valve Corp."), "valve");
        assert_eq!(jadro_jmena("NordVPN S.A."), "nordvpn");
        assert_eq!(jadro_jmena("Epic Games Inc."), "epic games");
        assert_eq!(jadro_jmena("JetBrains s.r.o."), "jetbrains");
        assert_eq!(jadro_jmena("Discord Fan Club s.r.o."), "discord fan club");
        // Samotná „forma" se neodřízne na prázdno.
        assert_eq!(jadro_jmena("Inc"), "inc");
    }

    #[test]
    fn mapa_znacek_sedi_na_soubory() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../static/appikony");
        let mut videno = std::collections::HashSet::new();
        for z in ZNACKY {
            assert!(
                dir.join(format!("{}.svg", z.soubor)).is_file(),
                "chybí static/appikony/{}.svg",
                z.soubor
            );
            assert!(videno.insert(z.soubor), "dvakrát {}", z.soubor);
            assert!(!z.exe.is_empty());
            // Každá značka musí mít aspoň jednu pojistku — a složka se
            // za pojistku počítá jen pod Program Files.
            assert!(
                !z.podpis.is_empty() || !z.slozky.is_empty(),
                "{} bez pojistky",
                z.soubor
            );
            for s in z.slozky {
                assert!(
                    s.starts_with("pf:"),
                    "{}: složka {s} mimo Program Files",
                    z.soubor
                );
            }
            for e in z.exe {
                assert_eq!(*e, e.to_lowercase(), "{e} musí být malými písmeny");
            }
            for p in z.podpis {
                assert_eq!(jadro_jmena(p), *p, "podpis {p} musí být jádro jména");
            }
        }
    }

    #[test]
    fn obecne_slozky_se_neberou() {
        let k = koreny();
        assert!(obecna_slozka(r"c:\", &k));
        assert!(obecna_slozka(r"c:\program files\", &k));
        assert!(obecna_slozka(r"c:\windows\system32\", &k));
        assert!(obecna_slozka(r"c:\users\jan\appdata\local\programs\", &k));
        assert!(!obecna_slozka(r"c:\program files\vendor\app\", &k));
    }

    const MANIFEST: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10" xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10">
  <Properties><DisplayName>Ukázka</DisplayName><Logo>Assets\StoreLogo.png</Logo></Properties>
  <Applications>
    <Application Id="Helper" Executable="tools\helper.exe" EntryPoint="Windows.FullTrustApplication">
      <uap:VisualElements DisplayName="Helper" Square150x150Logo="Assets\Helper150.png" Square44x44Logo="Assets\Helper44.png" Description="x" BackgroundColor="transparent"/>
    </Application>
    <Application Id="App" Executable="app/Main.exe" EntryPoint="Windows.FullTrustApplication">
      <uap:VisualElements DisplayName="Main" Square150x150Logo='Assets\Main150.png' Square44x44Logo = "Assets\Main44.png" Description="x"/>
    </Application>
  </Applications>
</Package>"#;

    #[test]
    fn logo_z_manifestu_podle_exe() {
        assert_eq!(
            logo_z_manifestu(MANIFEST, r"app\main.exe").as_deref(),
            Some(r"Assets\Main44.png")
        );
        assert_eq!(
            logo_z_manifestu(MANIFEST, r"tools\helper.exe").as_deref(),
            Some(r"Assets\Helper44.png")
        );
        // Neznámé .exe → první aplikace s logem.
        assert_eq!(
            logo_z_manifestu(MANIFEST, "jine.exe").as_deref(),
            Some(r"Assets\Helper44.png")
        );
        // Bez VisualElements → logo balíčku.
        let holy = r"<Package><Properties><Logo>Images\Logo.png</Logo></Properties><Applications><Application Id='A' Executable='a.exe'/></Applications></Package>";
        assert_eq!(
            logo_z_manifestu(holy, "a.exe").as_deref(),
            Some(r"Images\Logo.png")
        );
        assert_eq!(logo_z_manifestu("<Package/>", "a.exe"), None);
    }

    #[test]
    fn varianta_loga() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let soubory = s(&[
            "Square44x44Logo.scale-100.png",
            "Square44x44Logo.scale-200.png",
            "Square44x44Logo.targetsize-16.png",
            "Square44x44Logo.targetsize-48.png",
            "Square44x44Logo.targetsize-48_altform-unplated.png",
            "Square44x44Logo.targetsize-48_altform-lightunplated.png",
            "Square44x44Logo.targetsize-32_altform-unplated_contrast-black.png",
            "Square150x150Logo.scale-200.png",
        ]);
        assert_eq!(
            vyber_variantu("Square44x44Logo.png", &soubory).as_deref(),
            Some("Square44x44Logo.targetsize-48_altform-unplated.png")
        );
        let jen_scale = s(&[
            "Logo.scale-100.png",
            "Logo.scale-200.png",
            "Logo.scale-400.png",
        ]);
        assert_eq!(
            vyber_variantu("Logo.png", &jen_scale).as_deref(),
            Some("Logo.scale-200.png")
        );
        let presne = s(&["StoreLogo.png", "Jine.png"]);
        assert_eq!(
            vyber_variantu("storelogo.png", &presne).as_deref(),
            Some("StoreLogo.png")
        );
        assert_eq!(vyber_variantu("Chybi.png", &presne), None);
    }

    #[test]
    fn aumid_klasickeho_programu_je_cesta() {
        // FOLDERID_Windows + explorer.exe — tak ho vypisuje složka Aplikace.
        let p = cesta_z_aumid(r"{F38BF404-1D43-42F2-9305-67DE0B28FC23}\explorer.exe").unwrap();
        assert!(p.to_lowercase().ends_with(r"\explorer.exe"), "{p}");
        assert!(Path::new(&p).is_file(), "{p}");
        assert_eq!(
            cesta_z_aumid(r"C:\Tools\app.exe").as_deref(),
            Some(r"C:\Tools\app.exe")
        );
        // AUMID balíčku ani nesmysl cestou nejsou.
        assert_eq!(
            cesta_z_aumid("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"),
            None
        );
        assert_eq!(cesta_z_aumid("{nesmysl}\\a.exe"), None);
    }

    #[test]
    fn mistni_cesta_rozvine_tecky_a_odmitne_unc() {
        let dir = std::env::temp_dir().join("winsent-ikony-test");
        std::fs::create_dir_all(&dir).unwrap();
        let soubor = dir.join("a.exe");
        std::fs::write(&soubor, b"x").unwrap();
        let plna = win_sys::fspath::full_long_path(&soubor.to_string_lossy()).unwrap();
        // `..` přes neexistující složku: Win32 ho sbalí lexikálně.
        let s_teckami = format!(r"{}\neni\..\a.exe", dir.to_string_lossy());
        assert_eq!(mistni_cesta(&s_teckami).as_deref(), Some(plna.as_str()));
        // UNC, zařízení a relativní cesty se ani nezkoušejí.
        for p in [
            r"\\host.example\share\a.exe",
            r"\\?\C:\Windows\explorer.exe",
            r"\\?\UNC\host\share\a.exe",
            r"\\.\C:\Windows\explorer.exe",
            r"//host/share/a.exe",
            r"a.exe",
            r"C:a.exe",
        ] {
            assert_eq!(mistni_cesta(p), None, "{p}");
        }
        let _ = std::fs::remove_file(&soubor);
    }

    #[test]
    fn logo_z_manifestu_nesmi_ven_z_balicku() {
        let d = Path::new(r"C:\Program Files\WindowsApps\Pkg_1.0.0.0_x64__abc");
        let (s, j) = slozka_loga(d, r"Assets\Logo.png").unwrap();
        assert_eq!(s, d.join("Assets"));
        assert_eq!(j, "Logo.png");
        assert_eq!(
            slozka_loga(d, "Logo.png").map(|(_, j)| j).as_deref(),
            Some("Logo.png")
        );
        for zly in [
            r"\\attacker.example\s\x.png",
            r"//attacker.example/s/x.png",
            r"\Users\jan\x.png",
            r"..\Jiny\x.png",
            r"Assets\..\..\x.png",
            r"C:\x.png",
            r"Assets\",
        ] {
            assert_eq!(slozka_loga(d, zly), None, "{zly}");
        }
    }

    #[test]
    fn manifest_jen_ze_skutecneho_balicku() {
        let k = koreny();
        // Složka s AppxManifest.xml ve Stažených balíček není.
        assert!(!koren_balicku(
            Path::new(r"c:\users\jan\downloads\tool"),
            &k
        ));
        assert!(!koren_balicku(
            Path::new(r"c:\users\jan\downloads\Fake_1.0.0.0_x64__abcdefghijklm"),
            &k
        ));
        assert!(koren_balicku(
            Path::new(
                r"c:\windows\systemapps\microsoft.windows.startmenuexperiencehost_cw5n1h2txyewy"
            ),
            &k
        ));
        assert!(!koren_balicku(Path::new(r"c:\windows\temp"), &k));
    }

    #[test]
    fn sbirka_jen_pro_exe_primo_ve_slozce() {
        let z = |s: &str, i: &str| ArpZaznam {
            slozka: s.into(),
            ikona: i.into(),
            sbirka: false,
        };
        let mut idx = vec![
            z(r"d:\hry\", "minecraft"),
            z(r"d:\hry\jinahra\", "jinahra"),
            z(r"c:\program files\app\", "app"),
            z(r"c:\program files\app\", "app-wow"),
        ];
        oznac_sbirky(&mut idx);
        assert!(idx[0].sbirka);
        assert!(!idx[2].sbirka, "táž složka dvakrát sbírku nedělá");
        let ikona = |exe: &str| arp_shoda(&idx, exe).map(|z| z.ikona.as_str());
        assert_eq!(ikona(r"d:\hry\minecraftlauncher.exe"), Some("minecraft"));
        assert_eq!(ikona(r"d:\hry\nejakahra\helper.exe"), None);
        assert_eq!(ikona(r"d:\hry\jinahra\bin\x.exe"), Some("jinahra"));
        assert!(ikona(r"c:\program files\app\bin\x.exe").is_some_and(|i| i.starts_with("app")));
    }

    #[test]
    fn obvykla_slozka_s_predponou() {
        let k = koreny();
        assert!(v_obvykle_slozce(
            r"c:\program files\microsoft visual studio\2022\community\common7\ide\devenv.exe",
            &["pf:Microsoft Visual Studio"],
            &k
        ));
        assert!(v_obvykle_slozce(
            r"c:\program files\teamspeak 3 client\ts3client_win64.exe",
            &["pf:TeamSpeak*"],
            &k
        ));
        assert!(!v_obvykle_slozce(
            r"c:\program files\x.exe",
            &["pf:Discord"],
            &k
        ));
        assert!(!v_obvykle_slozce(
            r"c:\temp\program files\discord\discord.exe",
            &["pf:Discord"],
            &k
        ));
    }
}
