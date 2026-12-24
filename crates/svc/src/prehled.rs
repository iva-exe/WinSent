//! Sběr přehledu po deseti sekundách ze sampleru: provoz sítě per
//! aplikace a protějšek + aplikace, která systém nejvíc zatěžovala.
//!
//! Poslední minuta zůstává i v paměti. Databáze se zapisuje po dávkách,
//! takže bez toho by graf v Network byl o desítky sekund pozadu.

use std::collections::{HashMap, HashSet, VecDeque};

use core_types::proc::{NetAppDen, ProcRow};
use store::prehled::{Cil, Kbelik, SitAplikace, Top, CPU, DISK, GPU, KROK_S, RAM, SIT, SYS};
use win_sys::etw::NetTotals;

/// Kolik hotových kbelíků se drží v paměti (minuta).
const V_PAMETI: usize = 6;
/// Nejvýš tolik protějšků aplikace se z kbelíku zapíše zvlášť, zbytek
/// se sečte. Torrent mluví se stovkami strojů naráz a bez stropu by
/// sám zabral desítky megabajtů denně.
const MAX_CILU: usize = 8;

/// Komu proces patří.
#[derive(Clone)]
pub struct Majitel {
    pub identity_key: String,
    pub app_name: String,
    pub publisher: Option<String>,
}

#[derive(Default)]
struct Sit {
    app_name: String,
    publisher: Option<String>,
    cile: HashMap<(std::net::IpAddr, u16), (u64, u64)>,
}

#[derive(Default)]
struct Zatez {
    app_name: String,
    publisher: Option<String>,
    soucet: Dily,
}

/// Zátěž po druzích v pořadí SYS, CPU, RAM, GPU (procenta), disk (B/s).
type Dily = [f64; 5];
const DRUHY: [u8; 5] = [SYS, CPU, RAM, GPU, DISK];

/// Jeden proces, jak ho potřebuje součet zátěže.
struct Dil<'a> {
    key: &'a str,
    jmeno: &'a str,
    vydavatel: Option<&'a str>,
    cpu: f32,
    ws: u64,
    gpu: f32,
    disk: u64,
}

/// Rozdělaný kbelík a poslední hotové.
#[derive(Default)]
pub struct Sber {
    ts: i64,
    ticku: u32,
    sit: HashMap<String, Sit>,
    zatez: HashMap<String, Zatez>,
    hotove: VecDeque<Kbelik>,
}

/// Zátěž systému z dílčích procent — totéž jako `zatezSystemu`
/// v UI (lib/sysload.js). Sekce na ose musí jmenovat tutéž aplikaci,
/// která je v seznamu podle SYS první.
pub fn zatez_systemu(cpu: f64, ram: f64) -> f64 {
    let prumer = (cpu + ram) / 2.0;
    let max = cpu.max(ram);
    let w = (max / 100.0).min(1.0);
    prumer * (1.0 - w) + max * w
}

/// Zátěž aplikací v jednom vzorku: součet přes jejich procesy.
fn zateze<'a>(
    procesy: impl Iterator<Item = Dil<'a>>,
    ram_b: f64,
) -> HashMap<&'a str, (&'a str, Option<&'a str>, Dily)> {
    let mut m: HashMap<&str, (&str, Option<&str>, Dily)> = HashMap::new();
    for p in procesy {
        let e = m.entry(p.key).or_insert((p.jmeno, p.vydavatel, [0.0; 5]));
        e.2[1] += p.cpu as f64;
        if ram_b > 0.0 {
            e.2[2] += p.ws as f64 / ram_b * 100.0;
        }
        e.2[3] += p.gpu as f64;
        e.2[4] += p.disk as f64;
    }
    for (_, _, d) in m.values_mut() {
        d[0] = zatez_systemu(d[1], d[2]);
    }
    m
}

/// Kdo v každém druhu zátěže vede. `delitel` = počet sečtených vzorků.
fn vitezove<'a>(
    zateze: impl Iterator<Item = (&'a str, &'a str, Option<&'a str>, &'a Dily)> + Clone,
    delitel: f64,
) -> Vec<(u8, Option<Top>)> {
    DRUHY
        .iter()
        .enumerate()
        .map(|(i, druh)| {
            let top = zateze
                .clone()
                .filter(|z| !z.0.is_empty())
                .max_by(|a, b| a.3[i].total_cmp(&b.3[i]))
                .map(|(key, jmeno, vydavatel, d)| Top {
                    identity_key: key.to_string(),
                    app_name: jmeno.to_string(),
                    publisher: vydavatel.map(str::to_string),
                    hodnota: d[i] / delitel,
                })
                .filter(|t| store::prehled::stoji_za_rec(*druh, t.hodnota));
            (*druh, top)
        })
        .collect()
}

/// Nejnáročnější aplikace z historie procesů (doplnění dne před
/// aktualizací, kdy se přehled ještě neukládal). Prázdné = v tu chvíli
/// nejsou vzorky.
pub fn top_z_historie(
    radky: &[core_types::proc::HistProcRow],
    ram_b: f64,
) -> Vec<(u8, Option<Top>)> {
    let z = zateze(
        radky.iter().filter_map(|r| {
            Some(Dil {
                key: r.identity_key.as_deref()?,
                jmeno: r.app_name.as_deref().unwrap_or(&r.name),
                vydavatel: r.publisher.as_deref(),
                cpu: r.cpu_pct,
                ws: r.ws_bytes,
                gpu: r.gpu_pct.unwrap_or(0.0),
                disk: r.disk_r_bps + r.disk_w_bps,
            })
        }),
        ram_b,
    );
    if z.is_empty() {
        return Vec::new();
    }
    vitezove(z.iter().map(|(k, (j, v, d))| (*k, *j, *v, d)), 1.0)
}

impl Sber {
    /// Posune čas. Když začal nový kbelík, vrátí ten hotový k zápisu.
    pub fn posun(&mut self, now: i64) -> Option<Kbelik> {
        let ts = now - now.rem_euclid(KROK_S);
        if ts == self.ts {
            return None;
        }
        let hotovy = self.rozdelany();
        self.ts = ts;
        self.ticku = 0;
        self.sit.clear();
        self.zatez.clear();
        if hotovy.sit.is_empty() && hotovy.top.is_empty() {
            return None;
        }
        self.hotove.push_back(hotovy.clone());
        while self.hotove.len() > V_PAMETI {
            self.hotove.pop_front();
        }
        Some(hotovy)
    }

    /// Přičte provoz od minulého odběru.
    pub fn pricti_sit(&mut self, raw: &NetTotals, kdo: impl Fn(u32) -> Option<Majitel>) {
        for (k, (rx, tx)) in raw {
            // Proces, který skončil dřív, než ho sampler uviděl.
            let m = kdo(k.pid).unwrap_or_else(|| Majitel {
                identity_key: "pid:0".into(),
                app_name: "Neznámý proces".into(),
                publisher: None,
            });
            let s = self.sit.entry(m.identity_key).or_default();
            if s.app_name.is_empty() {
                s.app_name = m.app_name;
            }
            if s.publisher.is_none() {
                s.publisher = m.publisher;
            }
            let e = s.cile.entry((k.remote, k.port)).or_default();
            e.0 += rx;
            e.1 += tx;
        }
    }

    /// Přičte zátěž jednoho vzorku.
    pub fn pricti_zatez(&mut self, procs: &[ProcRow], ram_mb: u64) {
        self.ticku += 1;
        let z = zateze(
            procs.iter().map(|p| Dil {
                key: &p.identity_key,
                jmeno: &p.app_name,
                vydavatel: p.publisher.as_deref(),
                cpu: p.cpu_pct,
                ws: p.ws_bytes,
                gpu: p.gpu_pct,
                disk: p.disk_r_bps + p.disk_w_bps,
            }),
            ram_mb as f64 * 1024.0 * 1024.0,
        );
        for (key, (jmeno, vydavatel, dily)) in z {
            if key.is_empty() {
                continue;
            }
            if let Some(e) = self.zatez.get_mut(key) {
                for (s, d) in e.soucet.iter_mut().zip(dily) {
                    *s += d;
                }
            } else {
                self.zatez.insert(
                    key.to_string(),
                    Zatez {
                        app_name: jmeno.to_string(),
                        publisher: vydavatel.map(str::to_string),
                        soucet: dily,
                    },
                );
            }
        }
    }

    /// Rozdělaný kbelík v podobě k zápisu.
    fn rozdelany(&self) -> Kbelik {
        let sit: Vec<SitAplikace> = self
            .sit
            .iter()
            .filter_map(|(key, s)| {
                let mut cile: Vec<Cil> = s
                    .cile
                    .iter()
                    .filter(|(_, (rx, tx))| rx + tx > 0)
                    .map(|((ip, port), (rx, tx))| Cil {
                        adresa: ip.to_string(),
                        port: *port,
                        rx: *rx,
                        tx: *tx,
                    })
                    .collect();
                if cile.is_empty() {
                    return None;
                }
                cile.sort_by_key(|c| std::cmp::Reverse(c.rx + c.tx));
                if cile.len() > MAX_CILU {
                    let zbytek = cile.split_off(MAX_CILU);
                    cile.push(Cil {
                        adresa: String::new(),
                        port: 0,
                        rx: zbytek.iter().map(|c| c.rx).sum(),
                        tx: zbytek.iter().map(|c| c.tx).sum(),
                    });
                }
                Some(SitAplikace {
                    identity_key: key.clone(),
                    app_name: s.app_name.clone(),
                    publisher: s.publisher.clone(),
                    cile,
                })
            })
            .collect();
        let mut top = Vec::new();
        if self.ticku > 0 {
            top = vitezove(
                self.zatez.iter().map(|(key, z)| {
                    (
                        key.as_str(),
                        z.app_name.as_str(),
                        z.publisher.as_deref(),
                        &z.soucet,
                    )
                }),
                self.ticku as f64,
            );
            // Síť se počítá z provozu, ten je v kbelíku celý i s procesy,
            // které mezi dvěma vzorky stihly skončit.
            let bajtu = |a: &SitAplikace| a.cile.iter().map(|c| c.rx + c.tx).sum::<u64>();
            let vede = sit
                .iter()
                .max_by_key(|a| bajtu(a))
                .map(|a| Top {
                    identity_key: a.identity_key.clone(),
                    app_name: a.app_name.clone(),
                    publisher: a.publisher.clone(),
                    hodnota: bajtu(a) as f64 / KROK_S as f64,
                })
                .filter(|t| store::prehled::stoji_za_rec(SIT, t.hodnota));
            top.push((SIT, vede));
        }
        Kbelik {
            ts: self.ts,
            sit,
            top,
            disky: Vec::new(),
        }
    }

    /// Všechno, co je v paměti, a čas, od kterého se má brát odsud.
    /// Starší patří z databáze — úseky se nesmí překrýt, jinak by se
    /// provoz započítal dvakrát.
    pub fn pamet(&self) -> (i64, Vec<Kbelik>) {
        let mut v: Vec<Kbelik> = self.hotove.iter().cloned().collect();
        v.push(self.rozdelany());
        (v[0].ts, v)
    }
}

/// Provoz aplikace z paměti po kbelících.
pub fn historie(pamet: &[Kbelik], key: &str, from: i64, to: i64) -> Vec<(i64, u64, u64)> {
    vyber(pamet, from, to)
        .filter_map(|k| {
            let a = k.sit.iter().find(|a| a.identity_key == key)?;
            Some((
                k.ts,
                a.cile.iter().map(|c| c.rx).sum(),
                a.cile.iter().map(|c| c.tx).sum(),
            ))
        })
        .collect()
}

/// Provoz s danými adresami z paměti po kbelících.
pub fn historie_adres(pamet: &[Kbelik], adresy: &HashSet<String>, from: i64, to: i64) -> Vec<(i64, u64, u64)> {
    vyber(pamet, from, to)
        .filter_map(|k| {
            let (rx, tx) = k
                .sit
                .iter()
                .flat_map(|a| &a.cile)
                .filter(|c| adresy.contains(&c.adresa))
                .fold((0, 0), |s, c| (s.0 + c.rx, s.1 + c.tx));
            (rx + tx > 0).then_some((k.ts, rx, tx))
        })
        .collect()
}

fn vyber(pamet: &[Kbelik], from: i64, to: i64) -> impl Iterator<Item = &Kbelik> {
    pamet.iter().filter(move |k| k.ts >= from && k.ts <= to)
}

/// Přidá k nejnáročnějším aplikacím z databáze hotové kbelíky z paměti.
/// Rozdělaný ne: UI se na stejný čas podruhé neptá a zůstala by mu
/// půlka odpovědi.
pub fn pridej_top(
    aplikace: &mut Vec<(String, String)>,
    body: &mut Vec<(i64, u32, f32)>,
    pamet: &[Kbelik],
    druh: u8,
    from: i64,
    to: i64,
) {
    let od = body.last().map_or(from, |b| from.max(b.0 + 1));
    let hotove = &pamet[..pamet.len().saturating_sub(1)];
    for k in vyber(hotove, od, to) {
        let Some((_, t)) = k.top.iter().find(|(d, _)| *d == druh) else {
            continue;
        };
        let (key, jmeno, hodnota) = match t {
            Some(t) => (t.identity_key.as_str(), t.app_name.as_str(), t.hodnota),
            None => ("", "", 0.0),
        };
        let i = aplikace.iter().position(|a| a.0 == key).unwrap_or_else(|| {
            aplikace.push((key.to_string(), jmeno.to_string()));
            aplikace.len() - 1
        });
        body.push((k.ts, i as u32, hodnota as f32));
    }
}

/// Přidá k protějškům z databáze ty z paměti.
pub fn pridej_cile(cile: &mut Vec<Cil>, pamet: &[Kbelik], key: &str, from: i64, to: i64) {
    for a in vyber(pamet, from, to).flat_map(|k| k.sit.iter().filter(|a| a.identity_key == key)) {
        for c in &a.cile {
            match cile
                .iter_mut()
                .find(|x| x.adresa == c.adresa && x.port == c.port)
            {
                Some(x) => {
                    x.rx += c.rx;
                    x.tx += c.tx;
                }
                None => cile.push(c.clone()),
            }
        }
    }
    cile.sort_by_key(|c| std::cmp::Reverse(c.rx + c.tx));
}

/// Protějšky všech aplikací za poslední úseky (mapa v Network). Vrací
/// i délku v sekundách, aby z ní šla spočítat rychlost.
pub fn zive(pamet: &[Kbelik], now: i64) -> (u32, Vec<(String, Cil)>) {
    let od = now - now.rem_euclid(KROK_S) - 2 * KROK_S;
    let mut m: HashMap<(&str, &str, u16), (u64, u64)> = HashMap::new();
    for a in vyber(pamet, od, now).flat_map(|k| &k.sit) {
        for c in &a.cile {
            let e = m
                .entry((&a.identity_key, &c.adresa, c.port))
                .or_default();
            e.0 += c.rx;
            e.1 += c.tx;
        }
    }
    let mut v: Vec<(String, Cil)> = m
        .into_iter()
        .map(|((key, adresa, port), (rx, tx))| {
            let cil = Cil {
                adresa: adresa.to_string(),
                port,
                rx,
                tx,
            };
            (key.to_string(), cil)
        })
        .collect();
    v.sort_by_key(|(_, c)| std::cmp::Reverse(c.rx + c.tx));
    v.truncate(500);
    ((now - od).max(1) as u32, v)
}

/// Výsledek reverzního DNS. Neúspěch platí jen na čas: po probuzení se
/// ptá dřív, než naběhne Wi-Fi, a adresy by zůstaly beze jména napořád.
pub struct DnsJmeno {
    pub jmeno: Option<String>,
    /// Do kdy se znovu neptá; None = napořád.
    do_kdy: Option<std::time::Instant>,
}

impl DnsJmeno {
    pub fn new(p: win_sys::rdns::Preklad, ted: std::time::Instant) -> DnsJmeno {
        use win_sys::rdns::Preklad;
        let (jmeno, za) = match p {
            Preklad::Jmeno(j) => (Some(j), None),
            Preklad::NeniZaznam => (None, Some(6 * 3600)),
            Preklad::Docasne => (None, Some(600)),
        };
        DnsJmeno {
            jmeno,
            do_kdy: za.map(|s| ted + std::time::Duration::from_secs(s)),
        }
    }

    /// Platí ještě, nebo se má adresa přeložit znovu?
    pub fn plati(&self, ted: std::time::Instant) -> bool {
        self.do_kdy.is_none_or(|d| ted < d)
    }
}

/// Jména adres z reverzního DNS. Co v ní není, se ještě nezkoušelo.
pub type DnsCache = HashMap<std::net::IpAddr, DnsJmeno>;

/// Protějšek pro UI. Neznámou adresu dá přeložit na pozadí.
pub fn cil_se_jmenem(
    c: Cil,
    cache: &mut DnsCache,
    preloz: impl Fn(std::net::IpAddr),
) -> core_types::proc::NetCilRow {
    let ip: Option<std::net::IpAddr> = c.adresa.parse().ok();
    let jmeno = ip.and_then(|ip| match cache.get(&ip) {
        Some(j) if j.plati(std::time::Instant::now()) => j.jmeno.clone(),
        _ => {
            if collector_net::stoji_za_preklad(ip) {
                preloz(ip);
            } else {
                cache.insert(ip, DnsJmeno { jmeno: None, do_kdy: None });
            }
            None
        }
    });
    core_types::proc::NetCilRow {
        adresa: c.adresa,
        jmeno,
        port: c.port,
        rx: c.rx,
        tx: c.tx,
    }
}

/// Přidá k součtům aplikací z databáze ty z paměti; počítají se jen
/// protějšky, které projdou sítem `ktere`.
pub fn pridej_aplikace(
    apps: &mut Vec<NetAppDen>,
    pamet: &[Kbelik],
    from: i64,
    to: i64,
    ktere: impl Fn(&Cil) -> bool,
) {
    let mut zname: HashSet<String> = apps.iter().map(|a| a.identity_key.clone()).collect();
    for k in vyber(pamet, from, to) {
        for a in &k.sit {
            if !a.cile.iter().any(&ktere) {
                continue;
            }
            if zname.insert(a.identity_key.clone()) {
                apps.push(NetAppDen {
                    identity_key: a.identity_key.clone(),
                    app_name: a.app_name.clone(),
                    publisher: a.publisher.clone(),
                    ..Default::default()
                });
            }
            let Some(x) = apps.iter_mut().find(|x| x.identity_key == a.identity_key) else {
                continue;
            };
            x.rx += a.cile.iter().filter(|c| ktere(c)).map(|c| c.rx).sum::<u64>();
            x.tx += a.cile.iter().filter(|c| ktere(c)).map(|c| c.tx).sum::<u64>();
            x.last_ts = x.last_ts.max(k.ts);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use win_sys::etw::NetKey;

    // Krátký výpadek DNS nesmí nechat adresu beze jména do restartu.
    #[test]
    fn neuspesny_preklad_se_zopakuje() {
        use std::time::{Duration, Instant};
        use win_sys::rdns::Preklad;
        let ted = Instant::now();
        let za = |min: u64| ted + Duration::from_secs(min * 60);
        let j = DnsJmeno::new(Preklad::Jmeno("a.example".into()), ted);
        assert!(j.plati(za(100_000)));
        let d = DnsJmeno::new(Preklad::Docasne, ted);
        assert!(d.plati(za(9)) && !d.plati(za(11)));
        let n = DnsJmeno::new(Preklad::NeniZaznam, ted);
        assert!(n.plati(za(300)) && !n.plati(za(361)));

        let ip: std::net::IpAddr = "8.8.8.8".parse().unwrap();
        let cil = || Cil { adresa: "8.8.8.8".into(), port: 443, rx: 0, tx: 0 };
        let dotazu = std::cell::Cell::new(0);
        let mut cache = DnsCache::new();
        let zeptej = |cache: &mut DnsCache| {
            cil_se_jmenem(cil(), cache, |_| dotazu.set(dotazu.get() + 1)).jmeno
        };
        assert_eq!(zeptej(&mut cache), None);
        cache.insert(ip, DnsJmeno::new(Preklad::Docasne, ted));
        zeptej(&mut cache);
        assert_eq!(dotazu.get(), 1, "čerstvý neúspěch se neopakuje");
        cache.insert(ip, DnsJmeno { jmeno: None, do_kdy: Some(ted) });
        zeptej(&mut cache);
        assert_eq!(dotazu.get(), 2, "prošlý se zkusí znovu");
    }

    fn raw(pid: u32, ip: &str, rx: u64, tx: u64) -> (NetKey, (u64, u64)) {
        (
            NetKey {
                pid,
                remote: ip.parse().unwrap(),
                port: 443,
            },
            (rx, tx),
        )
    }

    fn kdo(pid: u32) -> Option<Majitel> {
        (pid < 100).then(|| Majitel {
            identity_key: "app:x".into(),
            app_name: "X".into(),
            publisher: None,
        })
    }

    #[test]
    fn zive_bere_jen_posledni_useky() {
        let mut s = Sber::default();
        for (t, rx) in [(1000, 100), (1010, 7), (1020, 5), (1030, 1)] {
            s.posun(t);
            s.pricti_sit(&[raw(1, "1.1.1.1", rx, 2)].into_iter().collect(), kdo);
        }
        let (sekund, v) = zive(&s.pamet().1, 1034);
        assert_eq!(sekund, 24);
        assert_eq!(v.len(), 1);
        assert_eq!((v[0].0.as_str(), v[0].1.rx, v[0].1.tx), ("app:x", 13, 6));
    }

    #[test]
    fn kbelik_secte_procesy_aplikace() {
        let mut s = Sber::default();
        assert!(s.posun(1003).is_none(), "prázdný kbelík se nezapisuje");
        s.pricti_sit(
            &[raw(1, "1.1.1.1", 10, 1), raw(2, "1.1.1.1", 5, 1), raw(900, "2.2.2.2", 3, 0)]
                .into_iter()
                .collect(),
            kdo,
        );
        assert!(s.posun(1009).is_none());
        // Rozdělaný kbelík je vidět hned.
        let (od, p) = s.pamet();
        assert_eq!(od, 1000);
        assert_eq!(historie(&p, "app:x", 0, 2000), vec![(1000, 15, 2)]);
        let k = s.posun(1010).expect("hotový kbelík");
        assert_eq!((k.ts, k.sit.len()), (1000, 2));
        // Hotový i nový rozdělaný; nic se nezapočítá dvakrát.
        s.pricti_sit(&[raw(1, "1.1.1.1", 7, 0)].into_iter().collect(), kdo);
        let (od, p) = s.pamet();
        assert_eq!(od, 1000);
        let mut cile = Vec::new();
        pridej_cile(&mut cile, &p, "app:x", 0, 2000);
        assert_eq!((cile.len(), cile[0].rx, cile[0].tx), (1, 22, 2));
        let mut apps = Vec::new();
        pridej_aplikace(&mut apps, &p, 0, 2000, |_| true);
        let x = apps.iter().find(|a| a.identity_key == "app:x").unwrap();
        assert_eq!((x.rx, x.last_ts), (22, 1010));
        // Jen jedna adresa: kdo s ní nemluvil, v seznamu není.
        let mut apps = Vec::new();
        pridej_aplikace(&mut apps, &p, 0, 2000, |c| c.adresa == "1.1.1.1");
        assert!(apps.iter().any(|a| a.identity_key == "app:x"));
        pridej_aplikace(&mut Vec::new(), &p, 0, 2000, |c| c.adresa == "9.9.9.9");
        let ktere = ["1.1.1.1".to_string()].into_iter().collect();
        assert_eq!(historie_adres(&p, &ktere, 0, 2000).len(), 2);
        assert!(historie_adres(&p, &HashSet::new(), 0, 2000).is_empty());
    }

    #[test]
    fn mnoho_protejsku_se_secte() {
        let mut s = Sber::default();
        s.posun(1000);
        let r: NetTotals = (1..=50u8)
            .map(|i| raw(1, &format!("10.0.0.{i}"), i as u64, 0))
            .collect();
        s.pricti_sit(&r, kdo);
        let k = s.posun(1010).unwrap();
        let cile = &k.sit[0].cile;
        assert_eq!(cile.len(), MAX_CILU + 1);
        assert_eq!(cile.last().unwrap().adresa, "");
        assert_eq!(cile.iter().map(|c| c.rx).sum::<u64>(), 1275, "nic se neztratí");
    }

    #[test]
    fn nejnarocnejsi_je_aplikace_ne_proces() {
        let p = |key: &str, cpu: f32| ProcRow {
            identity_key: key.into(),
            app_name: key.into(),
            cpu_pct: cpu,
            ..Default::default()
        };
        let mut s = Sber::default();
        s.posun(1000);
        // Dva procesy po 20 % dohromady přebijí jeden s 30 %.
        s.pricti_zatez(&[p("a", 20.0), p("a", 20.0), p("b", 30.0)], 1024);
        let k = s.posun(1010).unwrap();
        let kdo = |druh| {
            let t = &k.top.iter().find(|t| t.0 == druh).unwrap().1;
            t.as_ref().map(|t| t.identity_key.as_str())
        };
        assert_eq!((kdo(SYS), kdo(CPU)), (Some("a"), Some("a")));
        assert_eq!((kdo(GPU), kdo(DISK), kdo(SIT)), (None, None, None));
    }

    #[test]
    fn kazdy_druh_ma_sveho_viteze() {
        let p = |key: &str, cpu: f32, gpu: f32, disk: u64, ws_mb: u64| ProcRow {
            identity_key: key.into(),
            app_name: key.into(),
            cpu_pct: cpu,
            gpu_pct: gpu,
            disk_r_bps: disk,
            ws_bytes: ws_mb * 1024 * 1024,
            ..Default::default()
        };
        let mut s = Sber::default();
        s.posun(1000);
        for _ in 0..2 {
            s.pricti_zatez(
                &[
                    p("cpu", 50.0, 0.0, 0, 10),
                    p("hra", 10.0, 90.0, 0, 20),
                    p("zaloha", 1.0, 0.0, 9_000_000, 30),
                    p("pamet", 0.0, 0.0, 0, 800),
                ],
                1024,
            );
        }
        s.pricti_sit(&[raw(1, "1.1.1.1", 50_000, 0)].into_iter().collect(), self::kdo);
        s.posun(1010);
        let (_, pamet) = s.pamet();
        let mut jmena = Vec::new();
        for druh in [CPU, RAM, GPU, DISK, SIT] {
            let (mut a, mut b) = (Vec::new(), Vec::new());
            pridej_top(&mut a, &mut b, &pamet, druh, 0, 2000);
            assert_eq!(b.len(), 1, "rozdělaný kbelík se neposílá");
            jmena.push((a[b[0].1 as usize].0.clone(), b[0].2.round()));
        }
        let cekam = [
            ("cpu", 50.0),
            ("pamet", 78.0),
            ("hra", 90.0),
            ("zaloha", 9_000_000.0),
            ("app:x", 5000.0),
        ];
        for (j, c) in jmena.iter().zip(cekam) {
            assert_eq!((j.0.as_str(), j.1), c);
        }
        // Co už je z databáze, se z paměti nepřidá podruhé.
        let (mut a, mut b) = (vec![("cpu".into(), "cpu".into())], vec![(1000, 0, 50.0)]);
        pridej_top(&mut a, &mut b, &pamet, CPU, 0, 2000);
        assert_eq!(b.len(), 1);
    }

    // Vzorec musí sedět s lib/sysload.js.
    #[test]
    fn zatez_jako_v_ui() {
        assert!((zatez_systemu(100.0, 20.0) - 100.0).abs() < 1e-9);
        assert!((zatez_systemu(20.0, 60.0) - 52.0).abs() < 1e-9);
        assert_eq!(zatez_systemu(0.0, 0.0), 0.0);
    }
}
