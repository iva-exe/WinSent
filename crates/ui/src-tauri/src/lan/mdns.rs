//! mDNS / DNS-SD: co o sobě zařízení v síti sama hlásí (Chromecast,
//! AirPlay, tiskárny, chytrá domácnost…).
//!
//! Posílá se jen dotaz, a to z náhodného portu s prosbou o přímou
//! odpověď; na portu 5353 se neposlouchá.

use std::collections::HashMap;
use std::net::Ipv4Addr;

use super::text::cisty;

pub const PTR: u16 = 12;
const TXT: u16 = 16;
const SRV: u16 = 33;
const A: u16 = 1;
/// Nejvíc záznamů z jedné zprávy.
const MAX_ZAZNAMU: usize = 256;

/// Služby, na které se ptá, a jak jim říkat.
pub const SLUZBY: &[(&str, &str)] = &[
    ("_googlecast._tcp", "Chromecast"),
    ("_airplay._tcp", "AirPlay"),
    ("_raop._tcp", "AirPlay zvuk"),
    ("_spotify-connect._tcp", "Spotify Connect"),
    ("_sonos._tcp", "Sonos"),
    ("_androidtvremote2._tcp", "Android TV"),
    ("_amzn-wplay._tcp", "Fire TV"),
    ("_companion-link._tcp", "Apple zařízení"),
    ("_apple-mobdev2._tcp", "iPhone/iPad"),
    ("_device-info._tcp", "popis zařízení"),
    ("_ipp._tcp", "tisk"),
    ("_ipps._tcp", "tisk (šifrovaně)"),
    ("_printer._tcp", "tisk (LPD)"),
    ("_pdl-datastream._tcp", "tisk (přímý)"),
    ("_uscan._tcp", "skener"),
    ("_scanner._tcp", "skener"),
    ("_smb._tcp", "sdílené složky"),
    ("_afpovertcp._tcp", "sdílené složky Apple"),
    ("_adisk._tcp", "Time Machine"),
    ("_workstation._tcp", "počítač"),
    ("_rdlink._tcp", "Apple zařízení"),
    ("_ssh._tcp", "SSH"),
    ("_sftp-ssh._tcp", "SFTP"),
    ("_rfb._tcp", "vzdálená plocha (VNC)"),
    ("_http._tcp", "webová stránka"),
    ("_https._tcp", "webová stránka"),
    ("_hap._tcp", "HomeKit"),
    ("_matter._tcp", "Matter"),
    ("_matterc._udp", "Matter"),
    ("_meshcop._udp", "Thread"),
    ("_hue._tcp", "Philips Hue"),
    ("_shelly._tcp", "Shelly"),
    ("_esphomelib._tcp", "ESPHome"),
    ("_miio._udp", "Xiaomi Home"),
    ("_home-assistant._tcp", "Home Assistant"),
    ("_mqtt._tcp", "MQTT"),
    ("_nvstream._tcp", "GameStream"),
    ("_plexmediasvr._tcp", "Plex"),
    ("_octoprint._tcp", "3D tiskárna"),
    ("_axis-video._tcp", "kamera"),
    ("_rtsp._tcp", "video (RTSP)"),
    ("_homeconnect._tcp", "Home Connect"),
    ("_googlezone._tcp", "skupiny Google Home"),
    ("_sleep-proxy._udp", "hlídá spící Apple zařízení"),
];

pub fn popis_sluzby(sluzba: &str) -> Option<&'static str> {
    SLUZBY.iter().find(|s| s.0.eq_ignore_ascii_case(sluzba)).map(|s| s.1)
}

/// Dotaz s nejvýš pár desítkami otázek.
pub fn dotaz(otazky: &[(String, u16)]) -> Vec<u8> {
    let mut b = vec![0, 0, 0, 0];
    b.extend((otazky.len() as u16).to_be_bytes());
    b.extend([0; 6]);
    for (jmeno, typ) in otazky {
        for cast in jmeno.split('.').filter(|c| !c.is_empty() && c.len() < 64) {
            b.push(cast.len() as u8);
            b.extend(cast.as_bytes());
        }
        b.push(0);
        b.extend(typ.to_be_bytes());
        // Nejvyšší bit = odpověz přímo mně.
        b.extend(0x8001u16.to_be_bytes());
    }
    b
}

#[derive(Debug, Clone, PartialEq)]
pub enum Data {
    Ptr(String),
    Srv { port: u16, cil: String },
    Txt(Vec<(String, String)>),
    A(Ipv4Addr),
}

fn u16be(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(i..i + 2)?.try_into().ok()?))
}

/// Jméno od místa `i`; vrací i místo za ním. Odkazy smí jen dozadu, takže
/// se zpráva nemůže zacyklit.
fn jmeno(b: &[u8], mut i: usize) -> Option<(String, usize)> {
    let mut out: Vec<u8> = Vec::new();
    let mut konec = None;
    let mut mez = i;
    loop {
        let d = *b.get(i)? as usize;
        match d & 0xC0 {
            0 if d == 0 => {
                return Some((String::from_utf8_lossy(&out).into_owned(), konec.unwrap_or(i + 1)));
            }
            0 => {
                if !out.is_empty() {
                    out.push(b'.');
                }
                out.extend(b.get(i + 1..i + 1 + d)?);
                if out.len() > 255 {
                    return None;
                }
                i += 1 + d;
            }
            0xC0 => {
                let kam = (u16be(b, i)? & 0x3FFF) as usize;
                konec.get_or_insert(i + 2);
                if kam >= mez {
                    return None;
                }
                (mez, i) = (kam, kam);
            }
            _ => return None,
        }
    }
}

/// Záznamy z odpovědi. Nesmyslná zpráva dá, co se do chyby přečetlo.
pub fn rozbor(b: &[u8]) -> Vec<(String, Data)> {
    let mut out = Vec::new();
    let _ = (|| {
        // Jen odpovědi, ne cizí dotazy.
        if u16be(b, 2)? & 0x8000 == 0 {
            return None;
        }
        let otazek = u16be(b, 4)?;
        let zaznamu = [6, 8, 10].iter().filter_map(|i| u16be(b, *i)).map(usize::from).sum::<usize>();
        let mut i = 12;
        for _ in 0..otazek.min(64) {
            i = jmeno(b, i)?.1 + 4;
        }
        for _ in 0..zaznamu.min(MAX_ZAZNAMU) {
            let (kdo, k) = jmeno(b, i)?;
            let typ = u16be(b, k)?;
            let delka = u16be(b, k + 8)? as usize;
            let od = k + 10;
            let data = b.get(od..od + delka)?;
            i = od + delka;
            let d = match typ {
                PTR => jmeno(b, od).map(|j| Data::Ptr(j.0)),
                SRV if delka > 6 => jmeno(b, od + 6).and_then(|j| Some(Data::Srv { port: u16be(b, od + 4)?, cil: j.0 })),
                TXT => Some(Data::Txt(txt(data))),
                A => <[u8; 4]>::try_from(data).ok().map(|a| Data::A(a.into())),
                _ => None,
            };
            if let Some(d) = d {
                out.push((kdo, d));
            }
        }
        Some(())
    })();
    out
}

fn txt(mut b: &[u8]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    while let Some((d, zbytek)) = b.split_first() {
        let Some(t) = zbytek.get(..*d as usize) else { break };
        b = &zbytek[*d as usize..];
        let t = String::from_utf8_lossy(t);
        if let Some((k, v)) = t.split_once('=') {
            // Binární hodnoty nemá smysl ukazovat.
            if !k.is_empty() && !v.contains('\u{fffd}') && out.len() < 32 {
                out.push((cisty(k), cisty(v)));
            }
        }
    }
    out
}

/// Jedna služba jednoho zařízení.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sluzba {
    /// „_googlecast._tcp“
    pub typ: String,
    /// Jméno, které jí dal majitel („Obývák“).
    pub jmeno: String,
    pub port: u16,
    pub txt: Vec<(String, String)>,
}

/// Co z jedné odpovědi plyne o zařízeních.
#[derive(Debug, Default, PartialEq)]
pub struct Nalez {
    pub sluzby: Vec<(Ipv4Addr, Sluzba)>,
    /// Síťové jméno bez „.local“.
    pub jmena: Vec<(Ipv4Addr, String)>,
    /// Typy služeb, na které se vyplatí zeptat znovu.
    pub typy: Vec<String>,
}

fn bez_local(j: &str) -> Option<&str> {
    let i = j.len().checked_sub(6)?;
    j.get(i..).filter(|k| k.eq_ignore_ascii_case(".local")).map(|_| &j[..i])
}

/// „Obývák._googlecast._tcp.local“ → („Obývák“, „_googlecast._tcp“).
/// Jméno samo smí obsahovat tečky.
fn rozdel(instance: &str) -> Option<(&str, &str)> {
    let j = bez_local(instance)?;
    let proto = j.rfind("._")?;
    let i = j[..proto].rfind("._")?;
    Some((&j[..i], &j[i + 1..]))
}

/// Přiřadí záznamy zařízením. Většinou je to odesílatel, ale za spící
/// zařízení může odpovědět jiné — pak platí adresa ze záznamu A.
pub fn vyklad(zaznamy: &[(String, Data)], odesilatel: Ipv4Addr) -> Nalez {
    let mut n = Nalez::default();
    let mut adresy: HashMap<String, Ipv4Addr> = HashMap::new();
    for (kdo, d) in zaznamy {
        if let Data::A(ip) = d {
            // Víc adres jednoho jména: přednost má ta, ze které to přišlo.
            let e = adresy.entry(kdo.to_lowercase()).or_insert(*ip);
            if *ip == odesilatel {
                *e = *ip;
            }
        }
    }
    let mut sluzby: HashMap<String, (Ipv4Addr, Sluzba)> = HashMap::new();
    for (kdo, d) in zaznamy {
        match d {
            Data::Ptr(co) if kdo.to_lowercase().ends_with(".in-addr.arpa") => {
                let ctverice: Vec<u8> = kdo.split('.').take(4).filter_map(|c| c.parse().ok()).collect();
                if let ([d, c, b, a], Some(j)) = (&ctverice[..], bez_local(co)) {
                    n.jmena.push((Ipv4Addr::new(*a, *b, *c, *d), cisty(j)));
                }
            }
            Data::Ptr(co) if kdo.to_lowercase().starts_with("_services._dns-sd.") => {
                if let Some(t) = bez_local(co) {
                    n.typy.push(t.to_string());
                }
            }
            Data::Ptr(co) => {
                if rozdel(co).is_some() {
                    sluzby.entry(co.clone()).or_insert((odesilatel, Sluzba::default()));
                }
            }
            Data::Srv { port, cil } => {
                let e = sluzby.entry(kdo.clone()).or_insert((odesilatel, Sluzba::default()));
                e.1.port = *port;
                let ip = adresy.get(&cil.to_lowercase()).copied().unwrap_or(odesilatel);
                e.0 = ip;
                if let Some(j) = bez_local(cil) {
                    n.jmena.push((ip, cisty(j)));
                }
            }
            Data::Txt(t) => {
                sluzby.entry(kdo.clone()).or_insert((odesilatel, Sluzba::default())).1.txt = t.clone();
            }
            Data::A(_) => {}
        }
    }
    for (instance, (ip, mut s)) in sluzby {
        let Some((jmeno, typ)) = rozdel(&instance) else { continue };
        s.jmeno = cisty(jmeno);
        s.typ = cisty(typ);
        n.sluzby.push((ip, s));
    }
    n.sluzby.sort_by(|a, b| (a.0, &a.1.typ, &a.1.jmeno).cmp(&(b.0, &b.1.typ, &b.1.jmeno)));
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jm(b: &mut Vec<u8>, j: &str) {
        for c in j.split('|') {
            b.push(c.len() as u8);
            b.extend(c.as_bytes());
        }
        b.push(0);
    }
    fn zaz(b: &mut Vec<u8>, j: &str, typ: u16, data: &[u8]) {
        jm(b, j);
        b.extend(typ.to_be_bytes());
        b.extend([0x80, 1, 0, 0, 0, 120]);
        b.extend((data.len() as u16).to_be_bytes());
        b.extend(data);
    }
    fn odpoved() -> Vec<u8> {
        let mut b = vec![0, 0, 0x84, 0, 0, 0, 0, 4, 0, 0, 0, 0];
        let inst = "Obývák v1.2|_googlecast|_tcp|local";
        let mut d = Vec::new();
        jm(&mut d, inst);
        zaz(&mut b, "_googlecast|_tcp|local", PTR, &d);
        let mut d = vec![0, 0, 0, 0, 0x1f, 0x49];
        jm(&mut d, "abc|local");
        zaz(&mut b, inst, SRV, &d);
        zaz(&mut b, inst, TXT, b"\x0bfn=Ob\xc3\xbdv\xc3\xa1k\x0dmd=Chromecast\x03x=\xff");
        zaz(&mut b, "abc|local", A, &[192, 168, 1, 7]);
        b
    }

    #[test]
    fn chromecast_se_prida_ke_spravne_adrese() {
        let n = vyklad(&rozbor(&odpoved()), Ipv4Addr::new(192, 168, 1, 99));
        assert_eq!(n.sluzby.len(), 1);
        let (ip, s) = &n.sluzby[0];
        assert_eq!(*ip, Ipv4Addr::new(192, 168, 1, 7));
        assert_eq!((s.typ.as_str(), s.jmeno.as_str(), s.port), ("_googlecast._tcp", "Obývák v1.2", 8009));
        assert_eq!(s.txt, [("fn".into(), "Obývák".into()), ("md".into(), "Chromecast".into())]);
        assert_eq!(n.jmena, [(Ipv4Addr::new(192, 168, 1, 7), "abc".into())]);
    }

    #[test]
    fn useknuta_ani_zacyklena_zprava_nevadi() {
        let b = odpoved();
        for i in 0..b.len() {
            vyklad(&rozbor(&b[..i]), Ipv4Addr::LOCALHOST);
            let mut r = b.clone();
            r[i] ^= 0xFF;
            vyklad(&rozbor(&r), Ipv4Addr::LOCALHOST);
        }
        // Jméno odkazující samo na sebe a dopředu.
        let mut b = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 0];
        b.extend([0xC0, 12, 0, 12, 0, 1, 0, 0, 0, 1, 0, 2, 0xC0, 12]);
        assert!(rozbor(&b).is_empty());
        assert_eq!(jmeno(&[0xC0, 2, 0], 0), None);
    }

    #[test]
    fn jmeno_z_adresy() {
        let mut b = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 0];
        let mut d = Vec::new();
        jm(&mut d, "muj-telefon|local");
        zaz(&mut b, "7|1|168|192|in-addr|arpa", PTR, &d);
        let n = vyklad(&rozbor(&b), Ipv4Addr::LOCALHOST);
        assert_eq!(n.jmena, [(Ipv4Addr::new(192, 168, 1, 7), "muj-telefon".into())]);
    }

    #[test]
    fn dotaz_jde_prectit() {
        let b = dotaz(&[("_ipp._tcp.local".into(), PTR), ("1.0.168.192.in-addr.arpa".into(), PTR)]);
        assert_eq!(u16be(&b, 4), Some(2));
        let (j, k) = jmeno(&b, 12).unwrap();
        assert_eq!(j, "_ipp._tcp.local");
        assert_eq!(jmeno(&b, k + 4).unwrap().0, "1.0.168.192.in-addr.arpa");
        // Cizí dotaz není odpověď.
        assert!(rozbor(&b).is_empty());
    }
}
