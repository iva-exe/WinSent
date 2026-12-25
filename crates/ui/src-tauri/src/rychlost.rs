//! Měření rychlosti připojení (Connection) proti serverům LibreSpeed.
//!
//! LibreSpeed je otevřený projekt (LGPL-3.0) s veřejným seznamem serverů;
//! v Praze je provozuje CESNET a CZ.NIC. Odsud se používá jen jejich
//! protokol: `garbage.php` posílá náhodná data, `empty.php` je zahazuje
//! a slouží i k měření odezvy. Výsledek se serveru neposílá a dotaz na
//! vlastní IP adresu (`getIP.php`) se nevolá.
//!
//! Nic neběží samo: seznam se stáhne a servery se osloví až po kliknutí.
//! Měří proces okna pod uživatelem, služba o tom neví.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use win_sys::http::Spojeni;

const SEZNAM_HOST: &str = "librespeed.org";
const SEZNAM_CESTA: &str = "/backend-servers/servers.php";
/// Seznam je cizí text: strop na velikost i počet.
const SEZNAM_MAX: usize = 512 * 1024;
const SERVERU_MAX: usize = 100;
/// Jak dlouho platí stažený seznam se změřenou odezvou.
const SEZNAM_PLATI: Duration = Duration::from_secs(600);

// Hodnoty z LibreSpeedu: rozjezd TCP se do průměru nepočítá.
const ROZJEZD_DOWN: Duration = Duration::from_millis(1500);
const ROZJEZD_UP: Duration = Duration::from_millis(3000);
const VLAKEN_DOWN: usize = 6;
const VLAKEN_UP: usize = 4;
/// Nejdelší měření jednoho směru. Rychlá linka skončí dřív, viz `prirazka`.
const MERENI: Duration = Duration::from_secs(12);
const KROK: Duration = Duration::from_millis(100);
const UPLOAD_DAVKA: u32 = 20 * 1024 * 1024;
const LIMIT_MS: i32 = 5000;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Server {
    pub id: u32,
    pub jmeno: String,
    /// Kdo server provozuje.
    pub provozuje: String,
    pub ping_ms: Option<f32>,
    #[serde(skip)]
    host: String,
    #[serde(skip)]
    down: String,
    #[serde(skip)]
    up: String,
    #[serde(skip)]
    ping: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Stav {
    /// "" | servery | ping | down | up | hotovo | zastaveno | chyba
    pub faze: &'static str,
    pub chyba: String,
    pub server: Option<Server>,
    pub ping_ms: Option<f32>,
    pub jitter_ms: Option<f32>,
    /// Odezva při plném stahování a odesílání.
    pub ping_down_ms: Option<f32>,
    pub ping_up_ms: Option<f32>,
    pub down_mbps: Option<f32>,
    pub up_mbps: Option<f32>,
    /// Rychlost právě teď (Mb/s).
    pub ted_mbps: f32,
    /// Průběh pro graf, vzorek po `KROK`.
    pub graf_down: Vec<f32>,
    pub graf_up: Vec<f32>,
    /// Kolik se celkem přeneslo.
    pub preneseno: u64,
}

/// Jedno měření. Přerušené dobíhá na pozadí, ale svůj stav už nikomu
/// neukáže — okno čte vždycky jen to poslední.
#[derive(Default)]
struct Beh {
    stop: AtomicBool,
    stav: Mutex<Stav>,
}

impl Beh {
    fn uprav(&self, f: impl FnOnce(&mut Stav)) {
        f(&mut self.stav.lock().unwrap_or_else(|e| e.into_inner()));
    }

    fn stoji(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

static BEH: LazyLock<Mutex<Arc<Beh>>> = LazyLock::new(Default::default);
static SERVERY: Mutex<Option<(Instant, Vec<Server>)>> = Mutex::new(None);

fn posledni() -> Arc<Beh> {
    BEH.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Servery seřazené podle odezvy.
#[tauri::command(async)]
pub fn rychlost_servery() -> Result<Vec<Server>, String> {
    servery()
}

/// Spustí měření; bez `server` vybere ten s nejkratší odezvou.
#[tauri::command(async)]
pub fn rychlost_start(server: Option<u32>) -> Result<(), String> {
    let beh = Arc::new(Beh::default());
    beh.uprav(|s| s.faze = "servery");
    {
        let mut ted = BEH.lock().unwrap_or_else(|e| e.into_inner());
        ted.stop.store(true, Ordering::Relaxed);
        *ted = Arc::clone(&beh);
    }
    std::thread::Builder::new()
        .name("rychlost".into())
        .spawn(move || {
            let r = zmer(&beh, server);
            beh.uprav(|s| match r {
                Err(e) if !beh.stoji() => (s.faze, s.chyba) = ("chyba", e),
                _ if beh.stoji() => s.faze = "zastaveno",
                _ => s.faze = "hotovo",
            });
        })
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn rychlost_stop() {
    let b = posledni();
    b.stop.store(true, Ordering::Relaxed);
    // Hned, i když se zrovna čeká na síť.
    b.uprav(|s| {
        if ["servery", "ping", "down", "up"].contains(&s.faze) {
            s.faze = "zastaveno";
        }
    });
}

#[tauri::command]
pub fn rychlost_stav() -> Stav {
    let b = posledni();
    let s = b.stav.lock().unwrap_or_else(|e| e.into_inner());
    s.clone()
}

// ── servery ──

fn servery() -> Result<Vec<Server>, String> {
    // Zámek po celou dobu: dvě volání naráz by oslovila všechny dvakrát.
    let mut cache = SERVERY.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((kdy, s)) = cache.as_ref() {
        if kdy.elapsed() < SEZNAM_PLATI {
            return Ok(s.clone());
        }
    }
    let mut telo = Vec::new();
    Spojeni::nove(SEZNAM_HOST, LIMIT_MS)
        .and_then(|s| {
            s.get(SEZNAM_CESTA, |d| {
                telo.extend_from_slice(d);
                telo.len() <= SEZNAM_MAX
            })
        })
        .map_err(|e| format!("Seznam serverů LibreSpeed se nepodařilo stáhnout: {e}"))?;
    let mut seznam = cti_seznam(&telo);
    if seznam.is_empty() {
        return Err("Seznam serverů LibreSpeed nejde přečíst.".into());
    }
    std::thread::scope(|sc| {
        for s in &mut seznam {
            sc.spawn(|| {
                let Ok(spoj) = Spojeni::nove(&s.host, 2000) else { return };
                // První dotaz jen naváže spojení.
                let v: Vec<f32> = (0..3).map_while(|_| jeden_ping(&spoj, &s.ping)).collect();
                s.ping_ms = v.get(1..).and_then(|v| v.iter().copied().reduce(f32::min));
            });
        }
    });
    seznam.retain(|s| s.ping_ms.is_some());
    seznam.sort_by(|a, b| a.ping_ms.partial_cmp(&b.ping_ms).unwrap_or(std::cmp::Ordering::Equal));
    if seznam.is_empty() {
        return Err("Žádný server neodpověděl. Je počítač připojený k internetu?".into());
    }
    *cache = Some((Instant::now(), seznam.clone()));
    Ok(seznam)
}

/// Seznam z librespeed.org. Bere jen `https` a jméno domény — cizí text
/// nesmí Winsent poslat na adresu v domácí síti.
fn cti_seznam(json: &[u8]) -> Vec<Server> {
    let Ok(serde_json::Value::Array(pole)) = serde_json::from_slice(json) else {
        return Vec::new();
    };
    pole.iter().filter_map(cti_server).take(SERVERU_MAX).collect()
}

fn cti_server(v: &serde_json::Value) -> Option<Server> {
    let text = |k: &str| v.get(k)?.as_str().map(str::trim);
    let popis = |k: &str| -> String {
        text(k).unwrap_or("").chars().filter(|c| !c.is_control()).take(80).collect()
    };
    let adresa = text("server")?;
    let adresa = adresa.strip_prefix("https://").or_else(|| adresa.strip_prefix("//"))?;
    let (host, zaklad) = adresa.split_once('/').unwrap_or((adresa, ""));
    let znaky = |s: &str, navic: &str| {
        s.chars().all(|c| c.is_ascii_alphanumeric() || navic.contains(c))
    };
    // Poslední část jména začíná písmenem, takže to není IP adresa.
    let (_, koncovka) = host.rsplit_once('.')?;
    if host.len() > 253
        || !znaky(host, ".-")
        || !koncovka.starts_with(|c: char| c.is_ascii_alphabetic())
        || ["local", "lan", "localhost", "internal", "home", "arpa"]
            .contains(&koncovka.to_ascii_lowercase().as_str())
    {
        return None;
    }
    let cesta = |k: &str| {
        let c = format!("{zaklad}/{}", text(k)?);
        let c: Vec<&str> = c.split('/').filter(|c| !c.is_empty()).collect();
        let c = format!("/{}", c.join("/"));
        (c.len() < 200 && znaky(&c, "/._-") && !c.contains("..")).then_some(c)
    };
    Some(Server {
        id: v.get("id")?.as_u64()?.try_into().ok()?,
        jmeno: popis("name"),
        provozuje: popis("sponsorName"),
        ping_ms: None,
        host: host.to_ascii_lowercase(),
        down: cesta("dlURL")?,
        up: cesta("ulURL")?,
        ping: cesta("pingURL")?,
    })
}

// ── měření ──

/// Různá adresa pokaždé, ať odpověď nepodstrčí mezipaměť po cestě.
fn cesta(zaklad: &str, dalsi: &str) -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    format!("{zaklad}?r={ms}{}{dalsi}", N.fetch_add(1, Ordering::Relaxed))
}

fn jeden_ping(s: &Spojeni, cil: &str) -> Option<f32> {
    let c = cesta(cil, "");
    let t = Instant::now();
    s.get(&c, |_| true).ok()?;
    Some(t.elapsed().as_secs_f32() * 1000.0)
}

/// Nejkratší odezva a kolísání (průměrný rozdíl dvou po sobě jdoucích).
fn odezva(v: &[f32]) -> (Option<f32>, Option<f32>) {
    let ping = v.iter().copied().reduce(f32::min);
    let jitter = (v.len() > 1).then(|| {
        v.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>() / (v.len() - 1) as f32
    });
    (ping, jitter)
}

fn median(mut v: Vec<f32>) -> Option<f32> {
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied()
}

fn zmer(beh: &Arc<Beh>, chteny: Option<u32>) -> Result<(), String> {
    let seznam = servery()?;
    let server = chteny
        .and_then(|id| seznam.iter().find(|s| s.id == id))
        .unwrap_or(&seznam[0])
        .clone();
    if beh.stoji() {
        return Ok(());
    }
    beh.uprav(|s| (s.faze, s.server) = ("ping", Some(server.clone())));

    let mrtvy = |e: &dyn std::fmt::Display| format!("Server {} neodpovídá: {e}", server.jmeno);
    let spoj = Spojeni::nove(&server.host, LIMIT_MS).map_err(|e| mrtvy(&e))?;
    let _ = jeden_ping(&spoj, &server.ping);
    let mut v = Vec::new();
    for _ in 0..12 {
        if beh.stoji() {
            return Ok(());
        }
        v.extend(jeden_ping(&spoj, &server.ping));
        let (ping, jitter) = odezva(&v);
        beh.uprav(|s| (s.ping_ms, s.jitter_ms) = (ping, jitter));
        std::thread::sleep(Duration::from_millis(50));
    }
    if v.is_empty() {
        return Err(mrtvy(&"žádná odpověď"));
    }

    beh.uprav(|s| s.faze = "down");
    let (rychlost, ping) = smer(beh, &server, false)?;
    beh.uprav(|s| (s.down_mbps, s.ping_down_ms, s.ted_mbps) = (rychlost, ping, 0.0));
    if beh.stoji() {
        return Ok(());
    }
    beh.uprav(|s| s.faze = "up");
    let (rychlost, ping) = smer(beh, &server, true)?;
    beh.uprav(|s| (s.up_mbps, s.ping_up_ms, s.ted_mbps) = (rychlost, ping, 0.0));
    Ok(())
}

/// O kolik se měření za jeden krok zkrátí: na rychlé lince se průměr
/// ustálí dřív a dál by se jen zbytečně přenášela data. Vzorec
/// z LibreSpeedu, přepočtený na délku kroku.
fn prirazka(bajtu_za_s: f64) -> Duration {
    let strop = KROK.as_secs_f64() * 2.0;
    Duration::from_secs_f64((bajtu_za_s * 5.0 / 1e8 * KROK.as_secs_f64() / 0.2).min(strop))
}

/// Změří jeden směr: průměr po rozjezdu a odezvu při zátěži.
fn smer(beh: &Arc<Beh>, server: &Server, up: bool) -> Result<(Option<f32>, Option<f32>), String> {
    let konec = Arc::new(AtomicBool::new(false));
    let bajtu = Arc::new(AtomicU64::new(0));
    let odezvy = Arc::new(Mutex::new(Vec::new()));
    for i in 0..if up { VLAKEN_UP } else { VLAKEN_DOWN } {
        let (konec, bajtu, server) = (Arc::clone(&konec), Arc::clone(&bajtu), server.clone());
        // Na konci se na vlákna nečeká: visící spojení skončí samo.
        let _ = std::thread::Builder::new().name("rychlost-data".into()).spawn(move || {
            std::thread::sleep(Duration::from_millis(100 * i as u64));
            prenasej(&server, up, &konec, &bajtu);
        });
    }
    {
        let (konec, odezvy, server) = (Arc::clone(&konec), Arc::clone(&odezvy), server.clone());
        let _ = std::thread::Builder::new().name("rychlost-ping".into()).spawn(move || {
            let Ok(s) = Spojeni::nove(&server.host, LIMIT_MS) else { return };
            let _ = jeden_ping(&s, &server.ping);
            while !konec.load(Ordering::Relaxed) {
                if let Some(ms) = jeden_ping(&s, &server.ping) {
                    odezvy.lock().unwrap_or_else(|e| e.into_inner()).push(ms);
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        });
    }

    let rozjezd = if up { ROZJEZD_UP } else { ROZJEZD_DOWN };
    let start = Instant::now();
    let pred = beh.stav.lock().map_or(0, |s| s.preneseno);
    // Posledních `OKNO` kroků pro ručičku.
    const OKNO: usize = 8;
    let mut vzorky = std::collections::VecDeque::from([(start, 0u64)]);
    let mut od: Option<(Instant, u64)> = None;
    let mut bonus = Duration::ZERO;
    let mut vysledek = None;
    while !beh.stoji() {
        std::thread::sleep(KROK);
        let ted = Instant::now();
        let b = bajtu.load(Ordering::Relaxed);
        vzorky.push_back((ted, b));
        if vzorky.len() > OKNO {
            vzorky.pop_front();
        }
        let ted_mbps = mbps(vzorky[0], (ted, b));
        beh.uprav(|s| {
            s.ted_mbps = ted_mbps;
            s.preneseno = pred + b;
            if up { &mut s.graf_up } else { &mut s.graf_down }.push(ted_mbps);
        });
        match od {
            None if ted - start < rozjezd => {}
            None if b > 0 => od = Some((ted, b)),
            None if ted - start > rozjezd + Duration::from_secs(5) => break,
            None => {}
            Some(z) => {
                let rychlost = mbps(z, (ted, b));
                vysledek = Some(rychlost);
                bonus += prirazka(rychlost as f64 * 125_000.0);
                if ted - z.0 + bonus >= MERENI {
                    break;
                }
            }
        }
    }
    konec.store(true, Ordering::Relaxed);
    match vysledek {
        // Nula po rozjezdu znamená, že spojení mezitím spadlo.
        Some(r) if r > 0.0 => {
            let o = std::mem::take(&mut *odezvy.lock().unwrap_or_else(|e| e.into_inner()));
            Ok((Some(r), median(o)))
        }
        _ if beh.stoji() => Ok((None, None)),
        _ => Err(format!(
            "Server {} {}. Zkus jiný.",
            server.jmeno,
            if up { "nepřijímá data" } else { "neposílá data" }
        )),
    }
}

fn mbps(od: (Instant, u64), do_: (Instant, u64)) -> f32 {
    let s = (do_.0 - od.0).as_secs_f64();
    if s <= 0.0 {
        return 0.0;
    }
    (do_.1.saturating_sub(od.1) as f64 * 8.0 / 1e6 / s) as f32
}

fn prenasej(server: &Server, up: bool, konec: &AtomicBool, bajtu: &AtomicU64) {
    let dal = |n: usize| {
        bajtu.fetch_add(n as u64, Ordering::Relaxed);
        !konec.load(Ordering::Relaxed)
    };
    let blok = if up { nahodny_blok() } else { Vec::new() };
    while !konec.load(Ordering::Relaxed) {
        let r = Spojeni::nove(&server.host, LIMIT_MS).and_then(|s| loop {
            if konec.load(Ordering::Relaxed) {
                break Ok(());
            }
            let r = if up {
                s.post(&cesta(&server.up, ""), &blok, UPLOAD_DAVKA, dal)
            } else {
                s.get(&cesta(&server.down, "&ckSize=100"), |d| dal(d.len()))
            };
            if r.is_err() {
                break r;
            }
        });
        if r.is_err() {
            // Přetížený server nezahltit dalšími pokusy.
            std::thread::sleep(Duration::from_millis(300));
        }
    }
}

/// Náhodná data, ať je po cestě nic nezkomprimuje.
fn nahodny_blok() -> Vec<u8> {
    use std::hash::{BuildHasher, Hasher};
    let mut x = std::collections::hash_map::RandomState::new().build_hasher().finish() | 1;
    let mut v = Vec::with_capacity(64 * 1024);
    while v.len() < 64 * 1024 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        v.extend_from_slice(&x.to_le_bytes());
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seznam(server: &str, dl: &str) -> Vec<Server> {
        let j = serde_json::json!([{
            "id": 7, "name": "Praha\u{7}", "server": server, "sponsorName": "Kdosi",
            "dlURL": dl, "ulURL": "empty.php", "pingURL": "empty.php"
        }]);
        cti_seznam(j.to_string().as_bytes())
    }

    #[test]
    fn server_ze_seznamu() {
        let s = &seznam("https://Mereni.example.cz/zaklad/", "backend/garbage.php")[0];
        assert_eq!((s.host.as_str(), s.jmeno.as_str()), ("mereni.example.cz", "Praha"));
        assert_eq!(s.down, "/zaklad/backend/garbage.php");
        assert_eq!(seznam("//a.example", "g.php")[0].up, "/empty.php");
        assert!(cti_seznam(b"<html>").is_empty() && cti_seznam(b"{}").is_empty());
    }

    // Seznam je cizí text: do domácí sítě ani jinam než na https nevede.
    #[test]
    fn podvrzeny_server_se_zahodi() {
        for s in [
            "http://a.example.cz", "https://192.168.1.1", "https://localhost", "https://[::1]",
            "https://router.lan", "https://a.example.cz:8080", "https://jan@a.example.cz",
            "https://nas.local/x", "ftp://a.example.cz", "",
        ] {
            assert!(seznam(s, "g.php").is_empty(), "{s}");
        }
        for c in ["../g.php", "g.php?x=1", "g.php#x", "g php"] {
            assert!(seznam("https://a.example.cz", c).is_empty(), "{c}");
        }
    }

    #[test]
    fn odezva_a_kolisani() {
        assert_eq!(odezva(&[]), (None, None));
        assert_eq!(odezva(&[5.0]), (Some(5.0), None));
        assert_eq!(odezva(&[5.0, 7.0, 6.0]), (Some(5.0), Some(1.5)));
        assert_eq!(median(vec![9.0, 1.0, 5.0]), Some(5.0));
        assert_eq!(median(Vec::new()), None);
    }

    #[test]
    fn rychlost_a_zkraceni() {
        let t = Instant::now();
        // 125 MB za sekundu je 1000 Mb/s.
        assert_eq!(mbps((t, 0), (t + Duration::from_secs(1), 125_000_000)), 1000.0);
        assert_eq!(mbps((t, 0), (t, 5)), 0.0);
        // Pomalá linka se měří skoro celou dobu, gigabit asi třetinu.
        assert!(prirazka(125_000.0) < Duration::from_millis(5));
        assert_eq!(prirazka(125e6), Duration::from_millis(200));
    }

    // Skutečné měření (přenese stovky MB): cargo test -p ui -- --ignored ziva_rychlost --nocapture
    #[test]
    #[ignore]
    fn ziva_rychlost() {
        rychlost_start(None).unwrap();
        loop {
            std::thread::sleep(Duration::from_millis(500));
            let s = rychlost_stav();
            if ["hotovo", "chyba"].contains(&s.faze) {
                println!("{:?}", Stav { graf_down: vec![], graf_up: vec![], ..s.clone() });
                println!("{:?}", rychlost_servery().map(|v| v.into_iter().map(|s| (s.jmeno, s.ping_ms)).collect::<Vec<_>>()));
                assert_eq!(s.faze, "hotovo");
                break;
            }
        }
    }
}
