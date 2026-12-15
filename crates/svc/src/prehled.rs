//! Sběr přehledu po deseti sekundách ze sampleru: provoz sítě per
//! aplikace a protějšek + aplikace, která systém nejvíc zatěžovala.
//!
//! Poslední minuta zůstává i v paměti. Databáze se zapisuje po dávkách,
//! takže bez toho by graf v Network byl o desítky sekund pozadu.

use std::collections::{HashMap, HashSet, VecDeque};

use core_types::proc::{NetAppDen, ProcRow};
use store::prehled::{Cil, Kbelik, SitAplikace, Top, KROK_S};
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
    soucet: f64,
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

/// Nejnáročnější aplikace jednoho vzorku: součet procesů → SYS.
/// Položky jsou `(identita, jméno, vydavatel, cpu %, paměť B)`.
fn zateze<'a>(
    procesy: impl Iterator<Item = (&'a str, &'a str, Option<&'a str>, f32, u64)>,
    ram_b: f64,
) -> HashMap<&'a str, (&'a str, Option<&'a str>, f64)> {
    let mut m: HashMap<&str, (&str, Option<&str>, f64, u64)> = HashMap::new();
    for (key, jmeno, vydavatel, cpu, ws) in procesy {
        let e = m.entry(key).or_insert((jmeno, vydavatel, 0.0, 0));
        e.2 += cpu as f64;
        e.3 += ws;
    }
    m.into_iter()
        .map(|(k, (j, v, cpu, ws))| {
            let ram = if ram_b > 0.0 { ws as f64 / ram_b * 100.0 } else { 0.0 };
            (k, (j, v, zatez_systemu(cpu, ram)))
        })
        .collect()
}

/// Nejnáročnější aplikace z historie procesů (doplnění dne před
/// aktualizací, kdy se přehled ještě neukládal).
pub fn top_z_historie(radky: &[core_types::proc::HistProcRow], ram_b: f64) -> Option<Top> {
    zateze(
        radky.iter().filter_map(|r| {
            Some((
                r.identity_key.as_deref()?,
                r.app_name.as_deref().unwrap_or(&r.name),
                r.publisher.as_deref(),
                r.cpu_pct,
                r.ws_bytes,
            ))
        }),
        ram_b,
    )
    .into_iter()
    .max_by(|a, b| a.1 .2.total_cmp(&b.1 .2))
    .map(|(k, (j, v, sys))| Top {
        identity_key: k.to_string(),
        app_name: j.to_string(),
        publisher: v.map(str::to_string),
        sys_pct: sys as f32,
    })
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
        if hotovy.sit.is_empty() && hotovy.top.is_none() {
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
            procs.iter().map(|p| {
                (
                    p.identity_key.as_str(),
                    p.app_name.as_str(),
                    p.publisher.as_deref(),
                    p.cpu_pct,
                    p.ws_bytes,
                )
            }),
            ram_mb as f64 * 1024.0 * 1024.0,
        );
        for (key, (jmeno, vydavatel, sys)) in z {
            if key.is_empty() {
                continue;
            }
            if let Some(e) = self.zatez.get_mut(key) {
                e.soucet += sys;
            } else {
                self.zatez.insert(
                    key.to_string(),
                    Zatez {
                        app_name: jmeno.to_string(),
                        publisher: vydavatel.map(str::to_string),
                        soucet: sys,
                    },
                );
            }
        }
    }

    /// Rozdělaný kbelík v podobě k zápisu.
    fn rozdelany(&self) -> Kbelik {
        let sit = self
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
        let top = self
            .zatez
            .iter()
            .max_by(|a, b| a.1.soucet.total_cmp(&b.1.soucet))
            .map(|(key, z)| Top {
                identity_key: key.clone(),
                app_name: z.app_name.clone(),
                publisher: z.publisher.clone(),
                sys_pct: (z.soucet / self.ticku.max(1) as f64) as f32,
            });
        Kbelik {
            ts: self.ts,
            sit,
            top,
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

fn vyber(pamet: &[Kbelik], from: i64, to: i64) -> impl Iterator<Item = &Kbelik> {
    pamet.iter().filter(move |k| k.ts >= from && k.ts <= to)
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

/// Jména adres z reverzního DNS; None = zkoušeno, jméno není.
pub type DnsCache = HashMap<std::net::IpAddr, Option<String>>;

/// Protějšek pro UI. Neznámou adresu dá přeložit na pozadí.
pub fn cil_se_jmenem(
    c: Cil,
    cache: &mut DnsCache,
    preloz: impl Fn(std::net::IpAddr),
) -> core_types::proc::NetCilRow {
    let ip: Option<std::net::IpAddr> = c.adresa.parse().ok();
    let jmeno = ip.and_then(|ip| match cache.get(&ip) {
        Some(j) => j.clone(),
        None => {
            if collector_net::stoji_za_preklad(ip) {
                preloz(ip);
            } else {
                cache.insert(ip, None);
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

/// Přidá k součtům aplikací z databáze ty z paměti.
pub fn pridej_aplikace(apps: &mut Vec<NetAppDen>, pamet: &[Kbelik], from: i64) {
    let mut zname: HashSet<String> = apps.iter().map(|a| a.identity_key.clone()).collect();
    for k in vyber(pamet, from, i64::MAX) {
        for a in &k.sit {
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
            x.rx += a.cile.iter().map(|c| c.rx).sum::<u64>();
            x.tx += a.cile.iter().map(|c| c.tx).sum::<u64>();
            x.last_ts = x.last_ts.max(k.ts);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use win_sys::etw::NetKey;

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
        pridej_aplikace(&mut apps, &p, 0);
        let x = apps.iter().find(|a| a.identity_key == "app:x").unwrap();
        assert_eq!((x.rx, x.last_ts), (22, 1010));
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
        assert_eq!(k.top.unwrap().identity_key, "a");
    }

    // Vzorec musí sedět s lib/sysload.js.
    #[test]
    fn zatez_jako_v_ui() {
        assert!((zatez_systemu(100.0, 20.0) - 100.0).abs() < 1e-9);
        assert!((zatez_systemu(20.0, 60.0) - 52.0).abs() < 1e-9);
        assert_eq!(zatez_systemu(0.0, 0.0), 0.0);
    }
}
