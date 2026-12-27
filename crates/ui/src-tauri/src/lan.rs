//! Network → Lokální síť: jaká zařízení v síti jsou a co o sobě říkají.
//!
//! Běží v aplikaci pod uživatelem, ne ve službě: zpracovává odpovědi
//! cizích zařízení a na to není potřeba ani jedno právo navíc.
//!
//! Winsent se jen ptá (ARP, mDNS, UPnP, NetBIOS, ping) a jen v místní
//! síti; nastavení žádného zařízení nemění. Odesílá se, jen když je
//! záložka otevřená — bez hledání stačí tabulka, kterou Windows už mají.

mod druh;
mod http;
mod mdns;
mod netbios;
mod ptej;
mod text;
mod upnp;
mod vyrobce;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddrV4, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use win_sys::ipcfg::Adapter;
use win_sys::lan::{Mac, SitWindows};

/// Síť, kterou jde ukázat (adaptér s adresou v místním rozsahu).
#[derive(Debug, Clone, Serialize)]
pub struct Sit {
    pub index: u32,
    /// Stálé označení sítě od Windows; prázdné = zatím ji nepoznaly.
    pub id: String,
    pub adapter: String,
    pub popis: String,
    /// "ethernet" | "wifi" | "virtual" | "other"
    pub druh: String,
    /// Jméno sítě podle Windows a její druh: 0 veřejná, 1 soukromá,
    /// 2 doménová; None = Windows ji nezařadily.
    pub jmeno: String,
    pub kategorie: Option<i32>,
    pub ip: Ipv4Addr,
    pub predpona: u8,
    pub brana: Option<Ipv4Addr>,
    pub dns: Vec<String>,
    pub dhcp: bool,
    pub dhcp_server: Option<String>,
    pub rychlost_mbps: u64,
    pub mac: String,
    pub signal_pct: Option<u32>,
    /// Všechny adresy tohohle adaptéru; žádná z nich není cizí zařízení.
    #[serde(skip)]
    vlastni: Vec<Ipv4Addr>,
    /// Dotaz na jméno adresy zůstane doma: počítač se ptá jen místního
    /// serveru DNS.
    #[serde(skip)]
    dns_doma: bool,
}

/// Podle čeho se pozná, že je počítač v jiné síti.
type Klic = (u32, Ipv4Addr, String);

impl Sit {
    fn klic(&self) -> Klic {
        (self.index, self.ip, self.id.clone())
    }

    /// Síť, kterou uživatel označil za svou (soukromá nebo firemní).
    fn duveryhodna(&self) -> bool {
        matches!(self.kategorie, Some(1 | 2))
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Sluzba {
    pub nazev: String,
    pub port: u16,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Zarizeni {
    /// MAC; podle ní se zařízení pozná i s jinou adresou.
    pub mac: String,
    pub ip: String,
    pub dalsi_ip: Vec<String>,
    pub nahodna_mac: bool,
    pub vyrobce: Option<String>,
    pub jmeno: Option<String>,
    pub sitove_jmeno: Option<String>,
    pub skupina: Option<String>,
    pub model: Option<String>,
    pub vyrobce_hlasi: Option<String>,
    pub druh: &'static str,
    /// Podle čeho se poznalo zařízení, které samo nic neřeklo: "ios",
    /// "tuya", "jako_brana", "dotaz", "porty", "windows", "krabicka",
    /// "soukroma". Vysvětlení má UI (lan.js).
    pub poznano: Option<&'static str>,
    /// Název jeho webové stránky.
    pub titul: Option<String>,
    pub ja: bool,
    pub brana: bool,
    pub online: bool,
    pub sluzby: Vec<Sluzba>,
    /// Otevřené porty; None = ještě se nezjišťovaly.
    pub porty: Option<Vec<u16>>,
    /// Má vlastní stránku, kterou jde otevřít.
    pub stranka: bool,
    /// Směrovač, který řekne stav internetu.
    pub smerovac: bool,
    /// Všechno, co o sobě hlásí: (služba, klíč, hodnota).
    pub hlasi: Vec<(String, String, String)>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Prehled {
    pub site: Vec<Sit>,
    /// Index vybrané sítě; 0 = žádná není.
    pub vybrana: u32,
    pub zarizeni: Vec<Zarizeni>,
    /// Právě se hledá: (hotovo, celkem).
    pub hleda: Option<(usize, usize)>,
    pub hledano_ts: Option<i64>,
}

/// Co je o adrese známo z dotazů.
#[derive(Debug, Clone, Default)]
struct Fakta {
    dns: Option<String>,
    mdns: Option<String>,
    netbios: Option<netbios::Jmena>,
    sluzby: Vec<mdns::Sluzba>,
    upnp: Option<upnp::Popis>,
    porty: Option<Vec<u16>>,
    znaky: Option<Znaky>,
}

/// Co prozradilo zařízení, které samo nic neřeklo.
#[derive(Debug, Clone, Default)]
struct Znaky {
    ios: bool,
    tuya: bool,
    /// Stejná úvodní stránka správy jako u směrovače.
    jako_brana: bool,
    titul: Option<String>,
    odpoved: Option<ptej::Odpoved>,
    /// Druh podle portu, který jiná zařízení nemívají.
    port: Option<&'static str>,
    /// Odpověděl aspoň jeden ze zkoušených portů.
    otevreno: bool,
    /// S kolika skoky posílá odpovědi, viz [`KRABICKA`] a [`WINDOWS`].
    ttl: Option<u8>,
}

/// Port, který drží otevřený jen iPhone a iPad (synchronizace).
const PORT_IOS: u16 = 62078;
/// Místní ovládání zařízení na platformě Tuya (Smart Life).
const PORT_TUYA: u16 = 6668;
/// Další porty, které prozradí druh. Pořadí rozhoduje.
const PORTY_DRUHU: &[(u16, &str)] = &[
    (554, "kamera"),   // obraz (RTSP)
    (37777, "kamera"), // Dahua
    (34567, "kamera"), // XMeye
    (9100, "tiskarna"),
    (631, "tiskarna"),
    (515, "tiskarna"),
    (1400, "repro"), // Sonos
    (8060, "tv"),    // Roku
    (6466, "tv"),    // Android TV
    (6053, "domacnost"), // ESPHome
    (3389, "pocitac"),
    (445, "pocitac"),
];
/// Výchozí hodnota lwIP, síťové knihovny malých čipů. Telefony, Linux
/// a Apple posílají 64, Windows 128.
const KRABICKA: u8 = 255;
const WINDOWS: u8 = 128;

#[derive(Default)]
struct Stav {
    /// Která síť to je. Jiná = začít znovu.
    sit: Option<Klic>,
    /// Číslo sítě; hledání ze staré sítě se už nezapíše.
    kolo: u64,
    hleda: Option<(usize, usize)>,
    hledano_ts: Option<i64>,
    /// Kdo má adresu a kdy se naposledy ozval.
    adresy: HashMap<Ipv4Addr, (Mac, i64)>,
    v6: HashMap<Mac, BTreeSet<String>>,
    fakta: HashMap<Ipv4Addr, Fakta>,
    kontrola: Option<Instant>,
    /// Odkud pokračovat, když se mlčících nevejde do jedné kontroly víc.
    na_rade: usize,
    /// Kolikátý směrovač na cestě ven je už poskytovatelův; 0 = neozývá se.
    poskytovatel: Option<u8>,
}

static STAV: Mutex<Option<Stav>> = Mutex::new(None);
/// Má počítač baterii? Za běhu se to nemění.
static NOTEBOOK: OnceLock<bool> = OnceLock::new();

fn stav<T>(f: impl FnOnce(&mut Stav) -> T) -> T {
    let mut s = STAV.lock().unwrap_or_else(|e| e.into_inner());
    f(s.get_or_insert_with(Stav::default))
}

fn ted() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn mac_text(m: &[u8]) -> String {
    m.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}

/// Bez odezvy tak dlouho je zařízení pryč. Telefon ve spánku občas
/// jeden dotaz prospí, proto víc než jedna kontrola.
const PRYC_S: i64 = 100;
const KONTROLA: Duration = Duration::from_secs(30);
/// Nejvíc zařízení, o kterých se vede evidence.
const MAX_ADRES: usize = 1024;

impl Stav {
    fn ozval_se(&mut self, ip: Ipv4Addr, mac: Mac, kdy: Option<i64>) {
        if !self.adresy.contains_key(&ip) && self.adresy.len() >= MAX_ADRES {
            return;
        }
        let e = self.adresy.entry(ip).or_insert((mac, 0));
        if e.0 != mac {
            // Adresu dostal někdo jiný; co se vědělo, patřilo předchozímu.
            *e = (mac, 0);
            self.fakta.remove(&ip);
        }
        if let Some(t) = kdy {
            e.1 = e.1.max(t);
        }
    }
}

// ─────────────────────────────── sítě ───────────────────────────────

fn v_siti(ip: Ipv4Addr, sit: &Sit) -> bool {
    let maska = maska(sit.predpona);
    u32::from(ip) & maska == u32::from(sit.ip) & maska && ip != sit.ip && !sit.vlastni.contains(&ip)
}

fn maska(predpona: u8) -> u32 {
    u32::MAX.checked_shl(32 - u32::from(predpona.min(32))).unwrap_or(0)
}

/// Adresy k prohledání: celá síť, u větších než /22 jen okolí počítače.
fn k_prohledani(sit: &Sit) -> Vec<Ipv4Addr> {
    let predpona = if sit.predpona < 22 { 24 } else { sit.predpona };
    if predpona > 30 {
        return Vec::new();
    }
    let m = maska(predpona);
    let od = u32::from(sit.ip) & m;
    (od + 1..od | !m).map(Ipv4Addr::from).filter(|ip| v_siti(*ip, sit)).collect()
}

fn mistni(ip: &Ipv4Addr) -> bool {
    ip.is_private() || ip.is_link_local()
}

fn sit_z(a: &Adapter, windows: &[SitWindows], signal: Option<u32>, dns_doma: bool) -> Option<Sit> {
    let (ip, predpona) = *a.v4.iter().find(|(ip, p)| ip.is_private() && *p <= 30)?;
    if !a.up {
        return None;
    }
    let w = windows.iter().find(|w| w.adapter.eq_ignore_ascii_case(&a.guid));
    Some(Sit {
        index: a.index,
        id: w.map(|w| w.id.clone()).unwrap_or_default(),
        adapter: a.name.clone(),
        popis: a.description.clone(),
        druh: a.kind.to_string(),
        jmeno: w.map(|w| w.jmeno.clone()).unwrap_or_default(),
        kategorie: w.map(|w| w.druh),
        ip,
        predpona,
        brana: a.gateways.iter().find_map(|g| match g {
            IpAddr::V4(g) if mistni(g) => Some(*g),
            _ => None,
        }),
        dns: a.dns.iter().filter(|d| d.is_ipv4()).map(|d| d.to_string()).collect(),
        dhcp: a.dhcp,
        dhcp_server: a.dhcp_server.map(|d| d.to_string()),
        rychlost_mbps: a.link_mbps,
        mac: a.mac.clone(),
        signal_pct: signal.filter(|_| a.kind == "wifi"),
        vlastni: a.v4.iter().map(|v| v.0).collect(),
        dns_doma,
    })
}

/// Adresa, na kterou dotaz neopustí místní síť.
fn doma(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => mistni(v),
        IpAddr::V6(v) => v.segments()[0] & 0xfe00 == 0xfc00 || v.segments()[0] & 0xffc0 == 0xfe80,
    }
}

/// Sítě, nejdřív ta, přes kterou jde internet.
fn site(windows: &[SitWindows]) -> Vec<Sit> {
    let adaptery = win_sys::ipcfg::adapters();
    let signal = adaptery
        .iter()
        .any(|a| a.up && a.kind == "wifi")
        .then(|| win_sys::wlan::snapshot().0.iter().find_map(|w| w.connection.as_ref().map(|c| c.signal_pct)))
        .flatten();
    // Windows se můžou zeptat přes kterýkoli adaptér, proto platí všechny.
    let mut dns = adaptery.iter().filter(|a| a.up).flat_map(|a| &a.dns).peekable();
    let dns_doma = dns.peek().is_some() && dns.all(doma);
    let mut s: Vec<(u32, Sit)> =
        adaptery.iter().filter_map(|a| Some((a.metrika, sit_z(a, windows, signal, dns_doma)?))).collect();
    s.sort_by_key(|(m, s)| (s.brana.is_none(), *m));
    s.into_iter().map(|(_, s)| s).collect()
}

// ─────────────────────────────── přehled ───────────────────────────────

/// Zařízení, která jsou právě známá. Nic nehledá, jen jednou za půl
/// minuty ověří, že známá zařízení ještě odpovídají.
fn prehled(chci: Option<u32>) -> Prehled {
    // Pokaždé znovu: po přechodu na jinou síť nesmí platit druh té minulé,
    // podle něj se rozhoduje, jestli se smí prohledávat.
    let site = site(&win_sys::lan::site());
    let Some(sit) = site.iter().find(|s| Some(s.index) == chci).or(site.first()).cloned() else {
        return Prehled { site, ..Default::default() };
    };
    let sousede = win_sys::lan::sousede();
    let t = ted();
    let (zkontroluj, kolo) = stav(|s| {
        if s.sit.as_ref() != Some(&sit.klic()) {
            *s = Stav { sit: Some(sit.klic()), kolo: s.kolo + 1, ..Default::default() };
        }
        for n in sousede.iter().filter(|n| n.rozhrani == sit.index) {
            match n.ip {
                IpAddr::V4(ip) if v_siti(ip, &sit) => s.ozval_se(ip, n.mac, n.dosazitelny.then_some(t)),
                IpAddr::V6(ip) if s.v6.len() < MAX_ADRES || s.v6.contains_key(&n.mac) => {
                    let v = s.v6.entry(n.mac).or_default();
                    if v.len() < 8 {
                        v.insert(ip.to_string());
                    }
                }
                _ => {}
            }
        }
        let cas = s.kontrola.is_none_or(|k| k.elapsed() >= KONTROLA);
        let mut mlci: Vec<Ipv4Addr> = s.adresy.iter().filter(|(_, (_, v))| t - v > 20).map(|(ip, _)| *ip).collect();
        let zkontroluj = if cas && s.hleda.is_none() && !mlci.is_empty() {
            s.kontrola = Some(Instant::now());
            // Ve velké síti postupně, ať se dostane na všechny.
            mlci.sort_unstable();
            let od = s.na_rade % mlci.len();
            mlci.rotate_left(od);
            mlci.truncate(256);
            s.na_rade = od + mlci.len();
            Some(mlci)
        } else {
            None
        };
        (zkontroluj, s.kolo)
    });
    if let Some(mlci) = zkontroluj {
        let odkud = sit.ip;
        let _ = std::thread::Builder::new().name("lan-kontrola".into()).spawn(move || {
            na_vlaknech(mlci, 32, |ip| {
                if !plati(kolo) {
                    return;
                }
                if let Some(mac) = win_sys::lan::arp(ip, odkud) {
                    v_kole(kolo, |s| s.ozval_se(ip, mac, Some(ted())));
                }
            });
        });
    }
    stav(|s| {
        // Mezitím mohl jiný dotaz přepnout na jinou síť; cizí zařízení
        // se pod touhle neukážou.
        if s.kolo != kolo {
            return Prehled { site, ..Default::default() };
        }
        Prehled {
            zarizeni: zarizeni(s, &sit, t),
            vybrana: sit.index,
            hleda: s.hleda,
            hledano_ts: s.hledano_ts,
            site,
        }
    })
}

/// Je počítač pořád v síti, pro kterou se pracuje?
fn plati(kolo: u64) -> bool {
    stav(|s| s.kolo == kolo)
}

/// Zápis z vlákna na pozadí; po přepnutí na jinou síť se zahodí.
fn v_kole(kolo: u64, f: impl FnOnce(&mut Stav)) {
    stav(|s| {
        if s.kolo == kolo {
            f(s);
        }
    });
}

fn zarizeni(s: &Stav, sit: &Sit, t: i64) -> Vec<Zarizeni> {
    let mut podle_mac: HashMap<Mac, Vec<(Ipv4Addr, i64)>> = HashMap::new();
    // S MAC tohohle počítače se může hlásit leda podvržená odpověď.
    for (ip, (mac, kdy)) in s.adresy.iter().filter(|(_, (m, _))| mac_text(m) != sit.mac) {
        podle_mac.entry(*mac).or_default().push((*ip, *kdy));
    }
    let mut out: Vec<Zarizeni> = podle_mac
        .into_iter()
        .map(|(mac, mut ips)| {
            // Hlavní je brána, pak naposledy živá adresa.
            ips.sort_by_key(|(ip, kdy)| (Some(*ip) != sit.brana, std::cmp::Reverse(*kdy / 60), *ip));
            let online = ips.iter().any(|(_, k)| t - k < PRYC_S);
            let mut z = Zarizeni {
                mac: mac_text(&mac),
                ip: ips[0].0.to_string(),
                dalsi_ip: ips[1..].iter().take(8).map(|i| i.0.to_string()).chain(s.v6.get(&mac).into_iter().flatten().cloned()).collect(),
                nahodna_mac: vyrobce::nahodna(&mac),
                vyrobce: vyrobce::najdi(&mac).map(str::to_string),
                brana: ips.iter().any(|(ip, _)| Some(*ip) == sit.brana),
                online,
                ..Default::default()
            };
            let prazdna = Fakta::default();
            let f = ips.iter().find_map(|(ip, _)| s.fakta.get(ip)).unwrap_or(&prazdna);
            popis(&mut z, f);
            z
        })
        .collect();
    out.push(Zarizeni {
        mac: sit.mac.clone(),
        ip: sit.ip.to_string(),
        jmeno: std::env::var("COMPUTERNAME").ok(),
        druh: if *NOTEBOOK.get_or_init(|| win_sys::battery::battery().is_some()) { "notebook" } else { "pocitac" },
        ja: true,
        online: true,
        ..Default::default()
    });
    out.sort_by_key(|z| (!z.brana, !z.ja, !z.online, z.ip.parse::<Ipv4Addr>().ok()));
    out
}

fn popis(z: &mut Zarizeni, f: &Fakta) {
    let txt = |klic: &str| {
        f.sluzby.iter().flat_map(|s| &s.txt).find(|(k, v)| k.eq_ignore_ascii_case(klic) && !v.is_empty()).map(|(_, v)| v.clone())
    };
    // Televize s přehráváním ze sítě se vydávají za přehrávač Windows.
    let upnp = f
        .upnp
        .clone()
        .filter(|u| !u.model.as_deref().is_some_and(|m| m.starts_with("Windows Media Player")))
        .unwrap_or_default();
    let nb = f.netbios.as_ref();
    // „md“ u zvuku AirPlay znamená něco jiného, proto jen od Chromecastu.
    let model_cast = f
        .sluzby
        .iter()
        .filter(|s| s.typ.eq_ignore_ascii_case("_googlecast._tcp"))
        .find_map(|s| s.txt.iter().find(|(k, v)| k == "md" && !v.is_empty()))
        .map(|(_, v)| v.clone());
    z.model = txt("ty").or_else(|| upnp.model.clone()).or(model_cast).or_else(|| txt("model")).or_else(|| txt("am"));
    z.vyrobce_hlasi = upnp.vyrobce.clone().or_else(|| txt("manufacturer")).or_else(|| txt("usb_MFG"));
    // Jména služeb pro člověka; AirPlay zvuk má před jménem MAC a „@“.
    let sluzba = |typ: &str| {
        f.sluzby.iter().find(|s| s.typ.eq_ignore_ascii_case(typ) && !s.jmeno.is_empty()).map(|s| s.jmeno.clone())
    };
    z.sitove_jmeno = nb
        .and_then(|n| n.pocitac.clone())
        .or_else(|| f.dns.clone())
        .or_else(|| f.mdns.clone())
        .filter(|j| !nic_nerika(j));
    z.skupina = nb.and_then(|n| n.skupina.clone());
    z.jmeno = txt("fn")
        .or_else(|| sluzba("_airplay._tcp"))
        .or_else(|| sluzba("_companion-link._tcp"))
        .or_else(|| sluzba("_smb._tcp"))
        .or_else(|| sluzba("_ipp._tcp"))
        .or_else(|| upnp.jmeno.clone())
        .or_else(|| z.sitove_jmeno.clone());
    let mut videno = HashSet::new();
    for s in &f.sluzby {
        let nazev = mdns::popis_sluzby(&s.typ).map(str::to_string).unwrap_or_else(|| s.typ.clone());
        if videno.insert((nazev.clone(), s.port)) {
            z.sluzby.push(Sluzba { nazev: nazev.clone(), port: s.port });
        }
        for (k, v) in s.txt.iter().filter(|(_, v)| !v.is_empty()) {
            if z.hlasi.len() < 60 {
                z.hlasi.push((nazev.clone(), k.clone(), v.clone()));
            }
        }
    }
    if nb.is_some_and(|n| n.sdili) && !z.sluzby.iter().any(|s| s.port == 445) {
        z.sluzby.push(Sluzba { nazev: "sdílené složky".into(), port: 445 });
    }
    z.porty = f.porty.clone();
    z.smerovac = upnp.smerovac.is_some();
    z.stranka = stranka(f).is_some();
    z.titul = f.znaky.as_ref().and_then(|z| z.titul.clone());
    let odpoved = f.znaky.as_ref().and_then(|z| z.odpoved.clone()).unwrap_or_default();
    z.jmeno = z.jmeno.take().or(odpoved.jmeno);
    z.model = z.model.take().or(odpoved.model);
    z.vyrobce_hlasi = z.vyrobce_hlasi.take().or(odpoved.vyrobce.map(str::to_string));
    let text = [&z.jmeno, &z.sitove_jmeno, &z.model, &z.vyrobce_hlasi, &z.titul]
        .into_iter()
        .flatten()
        .map(|t| t.to_lowercase())
        .collect::<Vec<_>>()
        .join(" ");
    z.druh = druh::odhad(&druh::Stopy {
        brana: z.brana,
        ja: false,
        sluzby: f.sluzby.iter().map(|s| s.typ.as_str()).collect(),
        upnp: &upnp.typ,
        text,
        netbios: nb.is_some_and(|n| n.pocitac.is_some()),
        vyrobce: z.vyrobce.as_deref().unwrap_or(""),
    });
    if let Some(znaky) = f.znaky.as_ref().filter(|_| !z.brana) {
        let nemluvi = z.jmeno.is_none() && z.sluzby.is_empty() && znaky.titul.is_none();
        let (podle, druh) = match znaky {
            Znaky { odpoved: Some(o), .. } => ("dotaz", o.druh),
            Znaky { jako_brana: true, .. } => ("jako_brana", "ap"),
            Znaky { ios: true, .. } => ("ios", "telefon"),
            Znaky { tuya: true, .. } => ("tuya", "domacnost"),
            Znaky { port: Some(druh), .. } => ("porty", *druh),
            // Odtud jen odhad, UI ho tak i píše.
            _ if nemluvi && znaky.ttl == Some(WINDOWS) => ("windows", "pocitac"),
            _ if nemluvi && znaky.ttl == Some(KRABICKA) && !znaky.otevreno => ("krabicka", "domacnost"),
            _ if nemluvi && z.nahodna_mac => ("soukroma", "telefon"),
            _ => return,
        };
        z.poznano = Some(podle);
        if z.druh == "nezname" {
            z.druh = druh;
        }
    }
}

/// Jména, která si zařízení vyrobilo samo a člověku nic neřeknou:
/// „localhost“ a dlouhé UUID.
fn nic_nerika(j: &str) -> bool {
    j.eq_ignore_ascii_case("localhost")
        || (j.len() >= 32 && j.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
}

/// Porty, na kterých bývá stránka s nastavením.
const WEB: &[(u16, &str)] = &[(80, "http"), (443, "https"), (8080, "http"), (8443, "https"), (5000, "http"), (8123, "http"), (32400, "http")];

/// Kam vede „Otevřít stránku“: (protokol, port, cesta).
fn stranka(f: &Fakta) -> Option<(&'static str, u16, String)> {
    if let Some((p, c)) = f.upnp.as_ref().and_then(|u| u.stranka.clone()) {
        return Some(("http", p, c));
    }
    if let Some(s) = f.sluzby.iter().find(|s| s.typ.eq_ignore_ascii_case("_http._tcp") && s.port > 0) {
        return Some(("http", s.port, "/".into()));
    }
    let porty = f.porty.as_ref()?;
    WEB.iter().find(|(p, _)| porty.contains(p)).map(|(p, h)| (*h, *p, "/".into()))
}

// ─────────────────────────────── hledání ───────────────────────────────

/// Rozdělí práci mezi vlákna a počká na všechna.
fn na_vlaknech<T: Send + Sync + Clone>(prace: Vec<T>, vlaken: usize, f: impl Fn(T) + Sync) {
    let dalsi = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..vlaken.min(prace.len()) {
            // Vlákna skoro jen čekají na odpověď, stačí jim malý zásobník.
            let _ = std::thread::Builder::new().stack_size(256 * 1024).spawn_scoped(s, || {
                while let Some(p) = prace.get(dalsi.fetch_add(1, Ordering::Relaxed)) {
                    f(p.clone());
                }
            });
        }
    });
}

/// Vlákno, které se nemusí povést založit; hledání pak jen ví míň.
fn vedle<'s, 'e>(s: &'s std::thread::Scope<'s, 'e>, f: impl FnOnce() + Send + 's) {
    let _ = std::thread::Builder::new().spawn_scoped(s, f);
}

/// Pošle dotazy a sbírá odpovědi. Windows propouštějí odpověď na dotaz
/// do skupiny jen čtyři vteřiny, déle čekat nemá smysl.
fn sbirej(odkud: Ipv4Addr, dotazy: &[(Vec<u8>, SocketAddrV4)], opakuj: bool, mut f: impl FnMut(&[u8], Ipv4Addr)) {
    const CEKAT: Duration = Duration::from_millis(3300);
    let Ok(s) = UdpSocket::bind((odkud, 0)) else { return };
    let posli = || {
        for (d, kam) in dotazy {
            let _ = s.send_to(d, kam);
        }
    };
    posli();
    let zacatek = Instant::now();
    let mut podruhe = !opakuj;
    let mut b = [0u8; 9000];
    let mut zprav = 0;
    while zacatek.elapsed() < CEKAT && zprav < 4000 {
        if !podruhe && zacatek.elapsed() > Duration::from_millis(900) {
            podruhe = true;
            posli();
        }
        let _ = s.set_read_timeout(Some(Duration::from_millis(150)));
        if let Ok((n, std::net::SocketAddr::V4(od))) = s.recv_from(&mut b) {
            zprav += 1;
            f(&b[..n], *od.ip());
        }
    }
}

const MDNS: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(224, 0, 0, 251), 5353);
const SSDP: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(239, 255, 255, 250), 1900);

fn mdns_dotazy(otazky: Vec<String>) -> Vec<(Vec<u8>, SocketAddrV4)> {
    otazky
        .chunks(16)
        .map(|c| (mdns::dotaz(&c.iter().map(|o| (o.clone(), mdns::PTR)).collect::<Vec<_>>()), MDNS))
        .collect()
}

fn zapis_mdns(kolo: u64, sit: &Sit, n: mdns::Nalez) {
    v_kole(kolo, |s| {
        for (ip, sl) in n.sluzby.into_iter().filter(|(ip, _)| v_siti(*ip, sit)) {
            if s.fakta.len() >= MAX_ADRES && !s.fakta.contains_key(&ip) {
                continue;
            }
            let f = s.fakta.entry(ip).or_default();
            let volno = f.sluzby.len() < 40;
            match f.sluzby.iter_mut().find(|x| x.typ == sl.typ && x.jmeno == sl.jmeno) {
                Some(x) => {
                    if sl.port > 0 {
                        x.port = sl.port;
                    }
                    if !sl.txt.is_empty() {
                        x.txt = sl.txt;
                    }
                }
                None if volno => f.sluzby.push(sl),
                None => {}
            }
        }
        for (ip, j) in n.jmena.into_iter().filter(|(ip, j)| v_siti(*ip, sit) && !j.is_empty()) {
            if s.fakta.len() < MAX_ADRES || s.fakta.contains_key(&ip) {
                s.fakta.entry(ip).or_default().mdns.get_or_insert(j);
            }
        }
    });
}

/// Projde síť: kdo odpovídá, jak se jmenuje a co nabízí. Zhruba deset
/// vteřin; výsledky se zapisují průběžně.
fn prohledej(sit: &Sit, kolo: u64) {
    let vsichni = k_prohledani(sit);
    let celkem = vsichni.len();
    let hotovo = AtomicUsize::new(0);
    let typy = Mutex::new(BTreeSet::new());
    let popisy = Mutex::new(HashSet::new());
    std::thread::scope(|t| {
        vedle(t, || {
            na_vlaknech(vsichni, 96, |ip| {
                if !plati(kolo) {
                    return;
                }
                let mac = win_sys::lan::arp(ip, sit.ip);
                let h = hotovo.fetch_add(1, Ordering::Relaxed) + 1;
                v_kole(kolo, |s| {
                    if let Some(mac) = mac {
                        s.ozval_se(ip, mac, Some(ted()));
                    }
                    s.hleda = Some((h, celkem));
                });
            });
        });
        vedle(t, || {
            let otazky = std::iter::once("_services._dns-sd._udp.local".to_string())
                .chain(mdns::SLUZBY.iter().map(|s| format!("{}.local", s.0)))
                .collect();
            sbirej(sit.ip, &mdns_dotazy(otazky), true, |b, od| {
                if v_siti(od, sit) {
                    let n = mdns::vyklad(&mdns::rozbor(b), od);
                    let mut t = typy.lock().unwrap_or_else(|e| e.into_inner());
                    let volno = 128usize.saturating_sub(t.len());
                    t.extend(n.typy.iter().filter(|x| mdns::popis_sluzby(x).is_none()).take(volno).cloned());
                    zapis_mdns(kolo, sit, n);
                }
            });
        });
        vedle(t, || {
            let dotazy = ["upnp:rootdevice", "urn:schemas-upnp-org:device:InternetGatewayDevice:1"].map(|d| (upnp::dotaz(d), SSDP));
            sbirej(sit.ip, &dotazy, true, |b, od| {
                if v_siti(od, sit) {
                    if let Some((port, cesta)) = upnp::kde_popis(b, od) {
                        let mut p = popisy.lock().unwrap_or_else(|e| e.into_inner());
                        if p.len() < 128 {
                            p.insert((od, port, cesta));
                        }
                    }
                }
            });
        });
    });
    if !plati(kolo) {
        return;
    }
    // Druhé kolo: jména nalezených a služby, které první seznam neznal.
    let nalezeni: Vec<Ipv4Addr> = {
        let mut v = Vec::new();
        v_kole(kolo, |s| v = s.adresy.iter().filter(|(_, (_, k))| ted() - k < PRYC_S).map(|(ip, _)| *ip).collect());
        v
    };
    let popisy: Vec<_> = popisy.into_inner().unwrap_or_default().into_iter().collect();
    std::thread::scope(|t| {
        vedle(t, || {
            // Veřejnému serveru DNS do adres v domácí síti nic není.
            if !sit.dns_doma {
                return;
            }
            na_vlaknech(nalezeni.clone(), 24, |ip| {
                if let Some(j) = win_sys::rdns::resolve(IpAddr::V4(ip)) {
                    // Jen jméno zařízení, bez domény směrovače.
                    let j = text::neprazdny(j.split('.').next().unwrap_or(""));
                    v_kole(kolo, |s| s.fakta.entry(ip).or_default().dns = j);
                }
            });
        });
        vedle(t, || {
            let d: Vec<_> = nalezeni.iter().map(|ip| (netbios::dotaz(), SocketAddrV4::new(*ip, 137))).collect();
            sbirej(sit.ip, &d, true, |b, od| {
                if let (true, Some(j)) = (nalezeni.contains(&od), netbios::rozbor(b)) {
                    v_kole(kolo, |s| s.fakta.entry(od).or_default().netbios = Some(j));
                }
            });
        });
        vedle(t, || {
            let jmena = nalezeni.iter().map(|ip| {
                let [a, b, c, d] = ip.octets();
                format!("{d}.{c}.{b}.{a}.in-addr.arpa")
            });
            let nezname = typy.into_inner().unwrap_or_default().into_iter().take(32).map(|t| format!("{t}.local"));
            sbirej(sit.ip, &mdns_dotazy(nezname.chain(jmena).collect()), true, |b, od| {
                if v_siti(od, sit) {
                    zapis_mdns(kolo, sit, mdns::vyklad(&mdns::rozbor(b), od));
                }
            });
        });
        vedle(t, || {
            na_vlaknech(popisy, 12, |(ip, port, cesta)| {
                if !plati(kolo) {
                    return;
                }
                let Some(xml) = http::get(ip, port, &cesta) else { return };
                let p = upnp::popis(&xml, ip, port);
                v_kole(kolo, |s| {
                    let u = &mut s.fakta.entry(ip).or_default().upnp;
                    // Zařízení mívá popisů víc; ten se směrovačem má přednost
                    // a novější nahradí starý, po restartu se mění port.
                    if p.smerovac.is_some() || u.as_ref().is_none_or(|u| u.smerovac.is_none()) {
                        *u = Some(p);
                    }
                });
            });
        });
    });
}

/// Třetí kolo: kdo o sobě nic neřekl, toho prozradí pár portů, které
/// používá jen jeden druh zařízení, nebo jeho stránka. Jen v síti, které
/// uživatel věří.
fn doptej(sit: &Sit, kolo: u64) {
    if !sit.duveryhodna() || !plati(kolo) {
        return;
    }
    let mlci: Vec<Ipv4Addr> = stav(|s| zarizeni(s, sit, ted()))
        .iter()
        .filter(|z| !z.ja && !z.brana && z.online && z.jmeno.is_none())
        .filter_map(|z| z.ip.parse().ok())
        .take(128)
        .collect();
    let brana = OnceLock::new();
    let stranka_brany = || brana.get_or_init(|| sit.brana.and_then(|b| http::get(b, 80, "/"))).as_deref();
    na_vlaknech(mlci, 24, |ip| {
        if !plati(kolo) {
            return;
        }
        let porty = otevrene(ip, [PORT_IOS, PORT_TUYA, 80].into_iter().chain(PORTY_DRUHU.iter().map(|p| p.0)).collect(), 5);
        let mut z = Znaky {
            ios: porty.contains(&PORT_IOS),
            tuya: porty.contains(&PORT_TUYA),
            port: PORTY_DRUHU.iter().find(|(p, _)| porty.contains(p)).map(|(_, d)| *d),
            otevreno: !porty.is_empty(),
            ttl: win_sys::lan::ping_ttl(ip, 1000, 128).filter(|o| o.cil).map(|o| o.ttl),
            ..Default::default()
        };
        if !z.ios {
            z.odpoved = ptej::zeptej(ip, sit.ip);
            if porty.contains(&80) {
                let (html, oblast) = http::uvod(ip, 80);
                z.titul = html.as_deref().and_then(|h| text::znacka(h, "title")).or(oblast);
                z.jako_brana = html.is_some_and(|h| stejna_sprava(&h, stranka_brany()));
            }
        }
        v_kole(kolo, |s| s.fakta.entry(ip).or_default().znaky = Some(z));
    });
}

/// Které z portů odpovídají. Jen spojení, nic se neposílá.
fn otevrene(ip: Ipv4Addr, porty: Vec<u16>, vlaken: usize) -> Vec<u16> {
    let o = Mutex::new(Vec::new());
    na_vlaknech(porty, vlaken, |p| {
        if TcpStream::connect_timeout(&(ip, p).into(), Duration::from_millis(900)).is_ok() {
            o.lock().unwrap_or_else(|e| e.into_inner()).push(p);
        }
    });
    let mut o = o.into_inner().unwrap_or_default();
    o.sort_unstable();
    o
}

/// Opakovače a přístupové body mívají tutéž správu jako směrovač od
/// stejného výrobce. Prázdná nebo kratičká stránka nic nedokazuje.
fn stejna_sprava(html: &str, brana: Option<&str>) -> bool {
    html.trim().len() >= 80 && brana.is_some_and(|b| b.trim() == html.trim())
}

/// Rozdělané hledání. Konec se zapíše, i kdyby vlákno spadlo — jinak
/// by se už nikdy nedalo hledat znovu.
struct Hledani {
    sit: Sit,
    kolo: u64,
}

impl Hledani {
    /// `sama` = spouští se bez kliknutí, smí tedy jen do sítě, které
    /// uživatel věří.
    fn zacni(index: u32, sama: bool) -> Result<Self, String> {
        let p = prehled(Some(index));
        let sit = p
            .site
            .into_iter()
            .find(|s| s.index == index && p.vybrana == index)
            .ok_or("počítač už v téhle síti není")?;
        if sama && !sit.duveryhodna() {
            return Err("veřejná síť se sama neprohledává".into());
        }
        stav(|s| {
            if s.sit.as_ref() != Some(&sit.klic()) {
                return Err("počítač už v téhle síti není".to_string());
            }
            if s.hleda.is_some() {
                return Err("už se hledá".to_string());
            }
            s.hleda = Some((0, 0));
            Ok(Self { kolo: s.kolo, sit })
        })
    }

    fn bez(self) {
        prohledej(&self.sit, self.kolo);
        doptej(&self.sit, self.kolo);
    }
}

impl Drop for Hledani {
    fn drop(&mut self) {
        v_kole(self.kolo, |s| {
            s.hleda = None;
            s.hledano_ts = Some(ted());
            s.kontrola = Some(Instant::now());
        });
    }
}

/// Přehled pro můstek: prohledá síť a počká na výsledek. Veřejnou síť
/// neprohledává a na čerstvý výsledek se znovu neptá.
pub fn precti() -> Result<Prehled, String> {
    let p = prehled(None);
    let duveryhodna = p.site.iter().any(|s| s.index == p.vybrana && s.duveryhodna());
    if !duveryhodna || p.hledano_ts.is_some_and(|t| ted() - t < 300) {
        return Ok(p);
    }
    Hledani::zacni(p.vybrana, true)?.bez();
    Ok(prehled(Some(p.vybrana)))
}

// ─────────────────────────────── příkazy ───────────────────────────────

async fn v_poolu<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| format!("úloha spadla: {e}"))
}

/// Adresa z UI smí být jen zařízení, které Winsent v síti sám viděl.
fn znama(ip: &str) -> Result<Ipv4Addr, String> {
    let ip: Ipv4Addr = ip.parse().map_err(|_| "neplatná adresa")?;
    if mistni(&ip) && stav(|s| s.adresy.contains_key(&ip)) {
        Ok(ip)
    } else {
        Err("zařízení v téhle síti není".into())
    }
}

#[tauri::command]
pub async fn lan_prehled(sit: Option<u32>) -> Result<Prehled, String> {
    v_poolu(move || prehled(sit)).await
}

/// `sama` = hledání se spouští otevřením záložky, ne tlačítkem.
#[tauri::command]
pub async fn lan_prohledat(sit: u32, sama: bool) -> Result<(), String> {
    v_poolu(move || {
        let h = Hledani::zacni(sit, sama)?;
        std::thread::Builder::new()
            .name("lan-hledani".into())
            .spawn(move || h.bez())
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
    .await?
}

/// Odezva zařízení v milisekundách.
#[tauri::command]
pub async fn lan_odezva(ip: String) -> Result<Option<f32>, String> {
    let ip = znama(&ip)?;
    v_poolu(move || win_sys::lan::ping(ip, 1000)).await
}

/// Která zařízení teď odpovídají, pro „Najít vypnutím“: (na ping, aspoň
/// na dotaz ARP). ARP se zkouší, jen když ping mlčí.
#[tauri::command]
pub async fn lan_ozyva(ips: Vec<String>) -> Result<Vec<(bool, bool)>, String> {
    let ips: Vec<Ipv4Addr> = ips.iter().take(256).map(|ip| znama(ip)).collect::<Result<_, _>>()?;
    v_poolu(move || {
        let odkud = stav(|s| s.sit.as_ref().map(|s| s.1)).ok_or("počítač už v téhle síti není")?;
        let v = Mutex::new(vec![(false, false); ips.len()]);
        na_vlaknech(ips.into_iter().enumerate().collect(), 32, |(i, ip)| {
            let ping = win_sys::lan::ping(ip, 800).is_some();
            let o = (ping, ping || win_sys::lan::arp(ip, odkud).is_some());
            v.lock().unwrap_or_else(|e| e.into_inner())[i] = o;
        });
        Ok(v.into_inner().unwrap_or_else(|e| e.into_inner()))
    })
    .await?
}

/// Odezva po cestě ven: směrovač, první stroj poskytovatele, internet.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Cesta {
    smerovac: Option<f32>,
    poskytovatel: Option<f32>,
    /// Poskytovatelův směrovač se na ping vůbec ozývá.
    poskytovatel_znam: bool,
    internet: Option<f32>,
}

/// Veřejné servery DNS, kterých se dá zeptat na odezvu (Cloudflare,
/// Quad9). Druhý jen, když první mlčí. Posílá se prázdný ping.
const VENKU: [Ipv4Addr; 2] = [Ipv4Addr::new(1, 1, 1, 1), Ipv4Addr::new(9, 9, 9, 9)];

/// Kolikátý skok je první za domácí sítí. Rozsah 192.168 bývá druhý
/// směrovač nebo modem doma, ten poskytovateli nepatří.
fn najdi_poskytovatele(brana: Ipv4Addr) -> u8 {
    for skoku in 2..=5 {
        match win_sys::lan::ping_ttl(VENKU[0], 1000, skoku) {
            Some(o) if o.cil => return 0,
            Some(o) if o.kdo != brana && o.kdo.octets()[..2] != [192, 168] => return skoku,
            _ => {}
        }
    }
    0
}

/// Kde to vázne: jednou změří všechny tři. Volá se, jen když je
/// v aplikaci otevřený panel internetu.
#[tauri::command]
pub async fn lan_cesta(ip: String) -> Result<Cesta, String> {
    let brana = znama(&ip)?;
    v_poolu(move || {
        let (kolo, znam) = stav(|s| (s.kolo, s.poskytovatel));
        let skoku = znam.unwrap_or_else(|| {
            let n = najdi_poskytovatele(brana);
            v_kole(kolo, |s| s.poskytovatel = Some(n));
            n
        });
        let mut c = Cesta { poskytovatel_znam: skoku > 0, ..Default::default() };
        let Cesta { smerovac, poskytovatel, internet, .. } = &mut c;
        std::thread::scope(|t| {
            vedle(t, || *smerovac = win_sys::lan::ping(brana, 1000));
            if skoku > 0 {
                vedle(t, || *poskytovatel = win_sys::lan::ping_ttl(VENKU[0], 1000, skoku).map(|o| o.ms));
            }
            vedle(t, || *internet = VENKU.iter().find_map(|ip| win_sys::lan::ping(*ip, 1000)));
        });
        c
    })
    .await
}

/// Běžné služby domácích zařízení; čemu porty říkat, ví UI (porty.js).
const PORTY: &[u16] = &[
    21, 22, 23, 53, 80, 139, 443, 445, 515, 548, 554, 631, 1883, 3389, 5000, 5001, 5357, 5900, 7000, 8008, 8009, 8080, 8123, 8443, 9100, 32400, 62078,
];

/// Zkusí, na kterých běžných portech zařízení odpovídá. Jen spojení,
/// nic se neposílá.
#[tauri::command]
pub async fn lan_porty(ip: String) -> Result<Vec<u16>, String> {
    let ip = znama(&ip)?;
    v_poolu(move || {
        let kolo = stav(|s| s.kolo);
        let o = otevrene(ip, PORTY.to_vec(), 9);
        v_kole(kolo, |s| s.fakta.entry(ip).or_default().porty = Some(o.clone()));
        o
    })
    .await
}

/// Stav internetu, jak ho vidí směrovač. `vse` = i veřejná adresa
/// a otevřené porty; jinak jen čítače.
#[tauri::command]
pub async fn lan_smerovac(ip: String, vse: bool) -> Result<upnp::StavSmerovace, String> {
    let ip = znama(&ip)?;
    let sm = stav(|s| s.fakta.get(&ip).and_then(|f| f.upnp.as_ref()?.smerovac.clone())).ok_or("směrovač stav nehlásí")?;
    v_poolu(move || upnp::stav(ip, &sm, vse)).await
}

/// Otevře v prohlížeči stránku zařízení. Adresa se skládá tady: jen
/// zařízení v místní síti a jen stránka, kterou samo nabízí.
#[tauri::command]
pub async fn lan_otevrit(ip: String) -> Result<(), String> {
    let ip = znama(&ip)?;
    let (proto, port, cesta) = stav(|s| s.fakta.get(&ip).and_then(stranka)).ok_or("zařízení žádnou stránku nenabízí")?;
    crate::otevri_v_prohlizeci(&format!("{proto}://{ip}:{port}{cesta}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sit(ip: [u8; 4], predpona: u8) -> Sit {
        Sit {
            index: 1,
            adapter: String::new(),
            popis: String::new(),
            druh: "ethernet".into(),
            jmeno: String::new(),
            kategorie: Some(1),
            ip: ip.into(),
            predpona,
            brana: Some(Ipv4Addr::new(ip[0], ip[1], ip[2], 1)),
            dns: vec![],
            dhcp: true,
            dhcp_server: None,
            rychlost_mbps: 1000,
            mac: "00:00:00:00:00:01".into(),
            signal_pct: None,
            id: "a".into(),
            vlastni: vec![ip.into()],
            dns_doma: true,
        }
    }

    #[test]
    fn rozsah_hledani() {
        let s = sit([192, 168, 1, 10], 24);
        let v = k_prohledani(&s);
        assert_eq!(v.len(), 253);
        assert!(!v.contains(&s.ip) && !v.contains(&Ipv4Addr::new(192, 168, 1, 255)));
        assert_eq!(k_prohledani(&sit([10, 0, 5, 9], 22)).len(), 1021);
        // Velká firemní síť: jen okolí.
        let v = k_prohledani(&sit([10, 0, 5, 9], 8));
        assert_eq!(v.len(), 253);
        assert!(v.iter().all(|i| i.octets()[..3] == [10, 0, 5]));
        assert!(k_prohledani(&sit([10, 0, 5, 9], 31)).is_empty());
        assert!(v_siti(Ipv4Addr::new(192, 168, 1, 77), &s));
        assert!(!v_siti(Ipv4Addr::new(192, 168, 2, 77), &s));
        assert_eq!((maska(0), maska(24), maska(32)), (0, 0xFFFF_FF00, u32::MAX));
    }

    #[test]
    fn adresa_noveho_majitele_nezdedi_udaje() {
        let mut s = Stav::default();
        let ip = Ipv4Addr::new(192, 168, 1, 5);
        s.ozval_se(ip, [2; 6], Some(100));
        s.fakta.entry(ip).or_default().dns = Some("tiskarna".into());
        s.ozval_se(ip, [2; 6], None);
        assert!(s.fakta.contains_key(&ip));
        s.ozval_se(ip, [4; 6], Some(200));
        assert!(!s.fakta.contains_key(&ip));
        assert_eq!(s.adresy[&ip], ([4; 6], 200));
    }

    #[test]
    fn zarizeni_se_sklada_podle_mac() {
        let mut s = Stav::default();
        let brana: Mac = [0xE8, 0x0A, 0xB9, 0, 0, 1];
        s.ozval_se(Ipv4Addr::new(192, 168, 1, 1), brana, Some(1000));
        s.ozval_se(Ipv4Addr::new(192, 168, 1, 254), brana, Some(1000));
        s.ozval_se(Ipv4Addr::new(192, 168, 1, 7), [0xDA, 0, 0, 0, 0, 7], Some(10));
        s.fakta.entry(Ipv4Addr::new(192, 168, 1, 7)).or_default().dns = Some("Petruv-iPhone".into());
        let z = zarizeni(&s, &sit([192, 168, 1, 10], 24), 1010);
        assert_eq!(z.len(), 3);
        assert!(z[0].brana && z[0].online && z[0].druh == "router");
        assert_eq!((z[0].ip.as_str(), &z[0].dalsi_ip[..]), ("192.168.1.1", &["192.168.1.254".to_string()][..]));
        assert_eq!(z[0].vyrobce.as_deref(), Some("Cisco Systems"));
        assert!(z[1].ja);
        assert!(!z[2].online && z[2].nahodna_mac && z[2].druh == "telefon");
    }

    // Dvakrát totéž id by v UI shodilo vykreslení celé záložky.
    #[test]
    fn vlastni_adresy_nejsou_cizi_zarizeni() {
        let mut s = Stav::default();
        s.ozval_se(Ipv4Addr::new(192, 168, 1, 66), [0, 0, 0, 0, 0, 1], Some(1000));
        s.ozval_se(Ipv4Addr::new(192, 168, 1, 67), [0, 0, 0, 0, 0, 9], Some(1000));
        let mut kde = sit([192, 168, 1, 10], 24);
        let z = zarizeni(&s, &kde, 1000);
        assert_eq!(z.iter().map(|z| z.mac.as_str()).collect::<HashSet<_>>().len(), z.len());
        assert_eq!(z.len(), 2);
        kde.vlastni.push(Ipv4Addr::new(192, 168, 1, 11));
        assert!(!v_siti(Ipv4Addr::new(192, 168, 1, 11), &kde));
        assert!(!k_prohledani(&kde).contains(&Ipv4Addr::new(192, 168, 1, 11)));
    }

    #[test]
    fn mlcici_zarizeni_prozradi_znaky() {
        let druh = |mac: Mac, znaky: Znaky| {
            let mut z = Zarizeni {
                nahodna_mac: vyrobce::nahodna(&mac),
                vyrobce: vyrobce::najdi(&mac).map(str::to_string),
                ..Default::default()
            };
            popis(&mut z, &Fakta { znaky: Some(znaky), ..Default::default() });
            (z.poznano, z.druh)
        };
        let (karta, vymyslena) = ([0x98, 0x17, 0x3C, 0, 0, 1], [0x7E, 0, 0, 0, 0, 1]);
        assert_eq!(druh(karta, Znaky { ios: true, ..Default::default() }), (Some("ios"), "telefon"));
        assert_eq!(druh(karta, Znaky { tuya: true, ..Default::default() }), (Some("tuya"), "domacnost"));
        assert_eq!(druh(karta, Znaky { jako_brana: true, ..Default::default() }), (Some("jako_brana"), "ap"));
        assert_eq!(druh(vymyslena, Znaky::default()), (Some("soukroma"), "telefon"));
        let ttl = |t| Znaky { ttl: Some(t), ..Default::default() };
        assert_eq!(druh(karta, ttl(255)), (Some("krabicka"), "domacnost"));
        assert_eq!(druh(karta, Znaky { otevreno: true, ..ttl(255) }), (None, "nezname"));
        assert_eq!(druh(karta, ttl(128)), (Some("windows"), "pocitac"));
        assert_eq!(druh(vymyslena, ttl(64)), (Some("soukroma"), "telefon"));
        assert_eq!(druh(karta, ttl(64)), (None, "nezname"));
        assert_eq!(druh(karta, Znaky { port: Some("kamera"), otevreno: true, ..ttl(64) }), (Some("porty"), "kamera"));
        let ps = ptej::Odpoved { druh: "konzole", vyrobce: Some("Sony"), model: Some("PlayStation 5".into()), jmeno: None };
        assert_eq!(druh(karta, Znaky { odpoved: Some(ps), ..ttl(64) }), (Some("dotaz"), "konzole"));
        // Nic neřeklo a nic neprozradilo: nehádá se.
        assert_eq!(druh(karta, Znaky::default()), (None, "nezname"));
        let html = "x".repeat(100);
        assert!(stejna_sprava(&html, Some(&html)) && !stejna_sprava(&html, None) && !stejna_sprava("", Some("")));
    }

    #[test]
    fn jina_sit_se_stejnou_adresou_je_jina() {
        let a = sit([192, 168, 1, 10], 24);
        let b = Sit { id: "b".into(), kategorie: Some(0), ..a.clone() };
        assert_ne!(a.klic(), b.klic());
        assert!(a.duveryhodna() && !b.duveryhodna());
        assert!(!Sit { kategorie: None, ..a }.duveryhodna());
        let ip = |s: &str| doma(&s.parse().unwrap());
        assert!(ip("192.168.1.1") && ip("fe80::1") && ip("fd00::1"));
        assert!(!ip("1.1.1.1") && !ip("2606:4700::1111"));
    }

    #[test]
    fn stranka_jen_co_zarizeni_nabizi() {
        let mut f = Fakta::default();
        assert_eq!(stranka(&f), None);
        f.porty = Some(vec![22, 443]);
        assert_eq!(stranka(&f), Some(("https", 443, "/".into())));
        f.porty = Some(vec![22]);
        assert_eq!(stranka(&f), None);
        assert!(nic_nerika("81f2d5fc-ba81-4fd8-f44d-732059e3b20c") && !nic_nerika("Obyvaci-pokoj"));
        assert!(znama("8.8.8.8").is_err());
        assert!(znama("192.168.77.200").is_err());
        assert!(znama("x").is_err());
    }

    /// Skutečná síť. `cargo test -p ui zivy_pruzkum -- --ignored --nocapture`
    #[test]
    #[ignore = "posílá dotazy do místní sítě"]
    fn zivy_pruzkum() {
        let t = Instant::now();
        let p = precti().unwrap();
        println!("za {:?}", t.elapsed());
        for z in &p.zarizeni {
            println!(
                "{} {}… {:?} | {:?} | {:?} | {} {:?} | on {} | model {:?} | hlásí {:?} | {:?} | web {} smer {} hlasi {}",
                z.ip, &z.mac[..8], z.vyrobce, z.jmeno, z.sitove_jmeno, z.druh, z.poznano, z.online, z.model, z.vyrobce_hlasi,
                z.sluzby.iter().map(|s| &s.nazev).collect::<Vec<_>>(), z.stranka, z.smerovac, z.hlasi.len()
            );
            if z.smerovac {
                let ip = z.ip.parse().unwrap();
                let sm = stav(|s| s.fakta[&ip].upnp.as_ref().unwrap().smerovac.clone().unwrap());
                let mut r = upnp::stav(ip, &sm, true);
                r.verejna_ip = r.verejna_ip.map(|_| "(skrytá)".into());
                println!("   {r:?}");
            }
        }
    }
}
