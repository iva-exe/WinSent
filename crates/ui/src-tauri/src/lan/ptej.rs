//! Dotazy, na které odpovídá jen jedna značka nebo druh zařízení.
//!
//! Chytrá domácnost a konzole se v síti často neohlašují, ale na dotaz
//! svojí aplikace se představí. Posílá se jen „kdo jsi“; nic se tím
//! nenastavuje a nikam nepřihlašuje. Tvary dotazů jsou z otevřených
//! projektů python-miio, python-kasa, pywizlight, lifxlan
//! a pyps4-2ndscreen.

use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::text::neprazdny;

/// Jak se zařízení představilo.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Odpoved {
    pub druh: &'static str,
    pub vyrobce: Option<&'static str>,
    pub model: Option<String>,
    pub jmeno: Option<String>,
}

const XIAOMI: u16 = 54321;
const WIZ: u16 = 38899;
const KASA: u16 = 9999;
const TAPO: u16 = 20002;
const LIFX: u16 = 56700;
const GREE: u16 = 7000;
const PS4: u16 = 987;
const PS5: u16 = 9302;
const XBOX: u16 = 5050;
const WSD: u16 = 3702;

const PROBE: &str = concat!(
    r#"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope" "#,
    r#"xmlns:a="http://schemas.xmlsoap.org/ws/2004/08/addressing" xmlns:d="http://schemas.xmlsoap.org/ws/2005/04/discovery">"#,
    r#"<s:Header><a:Action>http://schemas.xmlsoap.org/ws/2005/04/discovery/Probe</a:Action>"#,
    r#"<a:MessageID>uuid:6f1c1f4e-5753-4000-8000-000000000001</a:MessageID>"#,
    r#"<a:To>urn:schemas-xmlsoap-org:ws:2005:04:discovery</a:To></s:Header><s:Body><d:Probe/></s:Body></s:Envelope>"#
);

/// Šifra Kasa: každý bajt se XORuje s předchozím zašifrovaným.
fn kasa(b: &[u8], sifruj: bool) -> Vec<u8> {
    let mut k = 171u8;
    b.iter()
        .map(|x| {
            let y = x ^ k;
            k = if sifruj { y } else { *x };
            y
        })
        .collect()
}

fn dotazy() -> Vec<(u16, Vec<u8>)> {
    let mut miio = vec![0x21, 0x31, 0, 0x20];
    miio.extend([0xFF; 28]);
    // Hlavička 36 bajtů, zpráva 2 = GetService.
    let mut lifx = vec![36, 0, 0, 0x34, b'W', b'S', 0, 1];
    lifx.extend([0; 24]);
    lifx.extend([2, 0, 0, 0]);
    let ps = |verze: &str| format!("SRCH * HTTP/1.1\ndevice-discovery-protocol-version:{verze}\n").into_bytes();
    vec![
        (XIAOMI, miio),
        (WIZ, br#"{"method":"getSystemConfig","params":{}}"#.to_vec()),
        (KASA, kasa(br#"{"system":{"get_sysinfo":{}}}"#, true)),
        (TAPO, vec![2, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0x46, 0x3C, 0xB5, 0xD3]),
        (LIFX, lifx),
        (GREE, br#"{"t":"scan"}"#.to_vec()),
        (PS4, ps("00020020")),
        (PS5, ps("00030010")),
        (XBOX, vec![0xDD, 0, 0, 0x0A, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 2]),
        (WSD, PROBE.as_bytes().to_vec()),
    ]
}

/// Zeptá se jednoho zařízení na všechno naráz. Nejdéle vteřinu a půl.
pub fn zeptej(ip: Ipv4Addr, odkud: Ipv4Addr) -> Option<Odpoved> {
    let s = UdpSocket::bind((odkud, 0)).ok()?;
    let dotazy = dotazy();
    let posli = || {
        for (port, d) in &dotazy {
            let _ = s.send_to(d, (ip, *port));
        }
    };
    posli();
    let zacatek = Instant::now();
    let mut podruhe = false;
    let mut b = [0u8; 4096];
    let mut zprav = 0;
    while zacatek.elapsed() < Duration::from_millis(1500) && zprav < 200 {
        if !podruhe && zacatek.elapsed() > Duration::from_millis(600) {
            podruhe = true;
            posli();
        }
        let _ = s.set_read_timeout(Some(Duration::from_millis(150)));
        // Zavřený port hlásí Windows jako chybu čtení; čeká se dál.
        if let Ok((n, SocketAddr::V4(od))) = s.recv_from(&mut b) {
            zprav += 1;
            if *od.ip() == ip {
                if let Some(o) = rozbor(od.port(), &b[..n]) {
                    return Some(o);
                }
            }
        }
    }
    None
}

fn text(v: &Value, klic: &str) -> Option<String> {
    neprazdny(v.get(klic)?.as_str()?)
}

fn rozbor(port: u16, b: &[u8]) -> Option<Odpoved> {
    let domacnost = |vyrobce, model, jmeno| Odpoved { druh: "domacnost", vyrobce: Some(vyrobce), model, jmeno };
    match port {
        // Samé jedničky místo čísla zařízení má dotaz, ne odpověď.
        XIAOMI => (b.len() >= 32 && b.starts_with(&[0x21, 0x31]) && b[8..12] != [0xFF; 4]).then(|| domacnost("Xiaomi", None, None)),
        WIZ => {
            let v: Value = serde_json::from_slice(b).ok()?;
            let model = text(v.get("result")?, "moduleName");
            Some(domacnost("WiZ", model, None))
        }
        KASA => {
            let v: Value = serde_json::from_slice(&kasa(b, false)).ok()?;
            let i = v.get("system")?.get("get_sysinfo")?;
            Some(domacnost("TP-Link Kasa", Some(text(i, "model")?), text(i, "alias")))
        }
        TAPO => {
            let v: Value = serde_json::from_slice(b.get(16..)?).ok()?;
            let r = v.get("result")?;
            let druh = if text(r, "device_type")?.contains("IPCAMERA") { "kamera" } else { "domacnost" };
            Some(Odpoved { druh, ..domacnost("TP-Link", text(r, "device_model"), None) })
        }
        LIFX => (b.len() >= 36 && b[32..34] == [3, 0]).then(|| domacnost("LIFX", None, None)),
        GREE => {
            let v: Value = serde_json::from_slice(b).ok()?;
            (text(&v, "t")? == "pack").then(|| domacnost("Gree", Some("klimatizace".into()), None))
        }
        PS4 | PS5 => {
            let t = String::from_utf8_lossy(b);
            if !t.starts_with("HTTP/1.1 ") {
                return None;
            }
            let pole = |k: &str| t.lines().find_map(|r| r.strip_prefix(k)).and_then(neprazdny);
            let model = match pole("host-type:")?.as_str() {
                "PS5" => "PlayStation 5",
                "PS4" => "PlayStation 4",
                _ => "PlayStation",
            };
            Some(Odpoved { druh: "konzole", vyrobce: Some("Sony"), model: Some(model.into()), jmeno: pole("host-name:") })
        }
        XBOX => b.starts_with(&[0xDD, 1]).then(|| Odpoved {
            druh: "konzole",
            vyrobce: Some("Microsoft"),
            model: Some("Xbox".into()),
            jmeno: None,
        }),
        WSD => wsd(&String::from_utf8_lossy(b)),
        _ => None,
    }
}

/// WS-Discovery: kamery (ONVIF), tiskárny a počítače s Windows.
fn wsd(t: &str) -> Option<Odpoved> {
    if !t.contains("ProbeMatch") {
        return None;
    }
    let druh = if t.contains("NetworkVideoTransmitter") || t.contains("onvif://") {
        "kamera"
    } else if t.contains("PrintDeviceType") || t.contains("ScanDeviceType") {
        "tiskarna"
    } else if t.contains(":Computer") {
        "pocitac"
    } else {
        return None;
    };
    // onvif://www.onvif.org/hardware/DS-2CD2042
    let cast = |k: &str| {
        let z = t.find(k)? + k.len();
        neprazdny(&t[z..].split(|c: char| c.is_whitespace() || c == '<' || c == '/').next()?.replace("%20", " "))
    };
    Some(Odpoved { druh, vyrobce: None, model: cast("onvif.org/hardware/"), jmeno: cast("onvif.org/name/") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dotazy_maji_spravny_tvar() {
        let d: std::collections::HashMap<_, _> = dotazy().into_iter().collect();
        assert_eq!(d[&XIAOMI].len(), 32);
        assert_eq!(d[&LIFX].len(), 36);
        assert_eq!(d[&TAPO].len(), 16);
        assert_eq!(kasa(&d[&KASA], false), br#"{"system":{"get_sysinfo":{}}}"#);
    }

    #[test]
    fn odpovedi() {
        let mut miio = vec![0x21, 0x31, 0, 0x20];
        miio.extend([0; 28]);
        assert_eq!(rozbor(XIAOMI, &miio).unwrap().vyrobce, Some("Xiaomi"));
        let k = kasa(br#"{"system":{"get_sysinfo":{"model":"HS110(EU)","alias":"Pra\u010dka"}}}"#, true);
        let o = rozbor(KASA, &k).unwrap();
        assert_eq!((o.model.as_deref(), o.jmeno.as_deref()), (Some("HS110(EU)"), Some("Pračka")));
        let mut t = vec![0; 16];
        t.extend(br#"{"result":{"device_type":"SMART.IPCAMERA","device_model":"C200"},"error_code":0}"#);
        assert_eq!(rozbor(TAPO, &t).unwrap().druh, "kamera");
        // Směrovače TP-Link a Mercusys odpoví jen hlavičkou.
        assert_eq!(rozbor(TAPO, &[2; 16]), None);
        let o = rozbor(PS5, b"HTTP/1.1 620 Server Standby\nhost-id:1\nhost-type:PS5\nhost-name:Obyvak\n").unwrap();
        assert_eq!((o.druh, o.model.as_deref(), o.jmeno.as_deref()), ("konzole", Some("PlayStation 5"), Some("Obyvak")));
        assert_eq!(rozbor(WIZ, br#"{"method":"getSystemConfig","result":{"moduleName":"ESP01_SHRGB1C_31"}}"#).unwrap().vyrobce, Some("WiZ"));
        let x = "<d:ProbeMatches><d:ProbeMatch><d:Types>dn:NetworkVideoTransmitter</d:Types><d:Scopes>onvif://www.onvif.org/name/Vchod%20kamera onvif://www.onvif.org/hardware/IPC-1</d:Scopes>";
        let o = rozbor(WSD, x.as_bytes()).unwrap();
        assert_eq!((o.druh, o.model.as_deref(), o.jmeno.as_deref()), ("kamera", Some("IPC-1"), Some("Vchod kamera")));
    }

    #[test]
    fn nesmysly_nic_nerozbiji() {
        for (port, d) in dotazy() {
            // Ozvěna vlastního dotazu není odpověď.
            assert_eq!(rozbor(port, &d), None, "{port}");
            for i in 0..d.len() {
                rozbor(port, &d[..i]);
            }
            rozbor(port, &[0xFF; 64]);
        }
    }
}
