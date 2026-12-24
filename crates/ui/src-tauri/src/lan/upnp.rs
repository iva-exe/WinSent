//! UPnP: popis zařízení a čtení stavu směrovače.
//!
//! Směrovači se posílají jen dotazy z uzavřeného výčtu [`Akce`]. UPnP
//! umí i otevírat porty nebo shodit připojení; takový příkaz tady
//! nejde sestavit.

use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

use serde::Serialize;

use super::http;
use super::text::{bloky, neprazdny, znacka};

/// Hledání zařízení (SSDP). MX = do kolika vteřin mají odpovědět.
pub fn dotaz(co: &str) -> Vec<u8> {
    format!("M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {co}\r\n\r\n").into_bytes()
}

/// Kde má zařízení popis. Bere se jen z adresy, ze které odpověď přišla.
pub fn kde_popis(odpoved: &[u8], odesilatel: Ipv4Addr) -> Option<(u16, String)> {
    let t = String::from_utf8_lossy(odpoved);
    if !t.starts_with("HTTP/1.1 200") {
        return None;
    }
    let radek = t.lines().find(|l| l.get(..9).is_some_and(|p| p.eq_ignore_ascii_case("location:")))?;
    let (ip, port, cesta) = http::url(&radek[9..])?;
    (ip == odesilatel).then_some((port, cesta))
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Popis {
    pub jmeno: Option<String>,
    pub vyrobce: Option<String>,
    pub model: Option<String>,
    /// „InternetGatewayDevice“, „MediaRenderer“…
    pub typ: String,
    /// Vlastní stránka zařízení (port, cesta).
    pub stranka: Option<(u16, String)>,
    pub smerovac: Option<Smerovac>,
}

/// Kam se ptát na stav internetu: (druh služby, port, cesta).
type Sluzba = (String, u16, String);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Smerovac {
    citace: Option<Sluzba>,
    pripojeni: Vec<Sluzba>,
}

pub fn popis(xml: &str, ip: Ipv4Addr, port: u16) -> Popis {
    let vyrobce = znacka(xml, "manufacturer");
    let mut model = znacka(xml, "modelName");
    if let (Some(m), Some(c)) = (&mut model, znacka(xml, "modelNumber")) {
        if !m.contains(&c) && c.len() < 24 {
            *m = format!("{m} {c}");
        }
    }
    let typ = znacka(xml, "deviceType").unwrap_or_default();
    let mut s = Smerovac::default();
    for b in bloky(xml, "service", 40) {
        let (Some(druh), Some(kam)) = (znacka(b, "serviceType"), znacka(b, "controlURL")) else { continue };
        let Some(jm) = druh.strip_prefix("urn:schemas-upnp-org:service:") else { continue };
        if !jm.bytes().all(|b| b.is_ascii_alphanumeric() || b == b':') {
            continue;
        }
        let Some((p, c)) = http::vuci(ip, port, &kam) else { continue };
        if jm.starts_with("WANCommonInterfaceConfig:") {
            s.citace.get_or_insert((druh.clone(), p, c));
        } else if (jm.starts_with("WANIPConnection:") || jm.starts_with("WANPPPConnection:")) && s.pripojeni.len() < 4 {
            s.pripojeni.push((druh.clone(), p, c));
        }
    }
    Popis {
        jmeno: znacka(xml, "friendlyName"),
        vyrobce,
        model,
        typ: typ.split(':').nth(3).unwrap_or("").to_string(),
        stranka: znacka(xml, "presentationURL").and_then(|u| http::vuci(ip, port, &u)),
        smerovac: (s.citace.is_some() || !s.pripojeni.is_empty()).then_some(s),
    }
}

/// Všechno, na co se směrovače smí zeptat. Samé čtení.
#[derive(Clone, Copy)]
enum Akce {
    Prijato,
    Odeslano,
    Stav,
    VerejnaIp,
    Pravidlo(u16),
}

impl Akce {
    fn jmeno(self) -> &'static str {
        match self {
            Akce::Prijato => "GetTotalBytesReceived",
            Akce::Odeslano => "GetTotalBytesSent",
            Akce::Stav => "GetStatusInfo",
            Akce::VerejnaIp => "GetExternalIPAddress",
            Akce::Pravidlo(_) => "GetGenericPortMappingEntry",
        }
    }
}

fn zeptej(ip: Ipv4Addr, s: &Sluzba, a: Akce) -> Option<String> {
    let (druh, port, cesta) = s;
    let jm = a.jmeno();
    let arg = match a {
        Akce::Pravidlo(i) => format!("<NewPortMappingIndex>{i}</NewPortMappingIndex>"),
        _ => String::new(),
    };
    let telo = format!(
        "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>\
         <u:{jm} xmlns:u=\"{druh}\">{arg}</u:{jm}></s:Body></s:Envelope>"
    );
    let hlavicky = format!("Content-Type: text/xml; charset=\"utf-8\"\r\nSOAPAction: \"{druh}#{jm}\"\r\n");
    http::posli(ip, *port, &http::Dotaz { metoda: "POST", cesta, hlavicky, telo: &telo })
}

/// Port otevřený z internetu na zařízení v síti.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Pravidlo {
    pub popis: String,
    pub protokol: String,
    pub zvenku: u16,
    pub kam: String,
    pub port: u16,
    pub zapnute: bool,
}

/// Stav internetu očima směrovače; None = neřekl.
#[derive(Debug, Clone, Default, Serialize)]
pub struct StavSmerovace {
    /// Čítače bajtů celé domácnosti. Bývají 32bitové a po 4 GB jdou
    /// od nuly, takže k něčemu je jen jejich rozdíl v čase.
    pub prijato: Option<u64>,
    pub odeslano: Option<u64>,
    pub pripojeno: Option<bool>,
    pub bezi_s: Option<u64>,
    pub verejna_ip: Option<String>,
    pub pravidla: Option<Vec<Pravidlo>>,
}

fn cislo(xml: &str, z: &str) -> Option<u64> {
    znacka(xml, z)?.parse().ok()
}

/// `vse` = i údaje, které se mění zřídka; jinak jen čítače provozu.
pub fn stav(ip: Ipv4Addr, s: &Smerovac, vse: bool) -> StavSmerovace {
    // Pomalý nebo zlomyslný směrovač nesmí zdržet donekonečna.
    let konec = Instant::now() + Duration::from_secs(12);
    let mut o = StavSmerovace::default();
    if let Some(c) = &s.citace {
        o.prijato = zeptej(ip, c, Akce::Prijato).and_then(|x| cislo(&x, "NewTotalBytesReceived"));
        o.odeslano = zeptej(ip, c, Akce::Odeslano).and_then(|x| cislo(&x, "NewTotalBytesSent"));
    }
    if !vse {
        return o;
    }
    // Směrovač hlásí i nepoužitá připojení; platí to, které je připojené.
    // Některé směrovače na stav neodpovídají, i když veřejnou adresu řeknou.
    for p in s.pripojeni.iter().take_while(|_| Instant::now() < konec) {
        let x = zeptej(ip, p, Akce::Stav);
        let ano = x
            .as_deref()
            .and_then(|x| znacka(x, "NewConnectionStatus"))
            .map(|v| v.eq_ignore_ascii_case("connected"));
        if ano == Some(false) {
            o.pripojeno = Some(false);
            continue;
        }
        let verejna = zeptej(ip, p, Akce::VerejnaIp)
            .and_then(|x| znacka(&x, "NewExternalIPAddress"))
            .filter(|a| a.parse::<Ipv4Addr>().is_ok_and(|a| !a.is_unspecified()));
        if ano.is_none() && verejna.is_none() {
            continue;
        }
        o.pripojeno = Some(true);
        o.bezi_s = x.as_deref().and_then(|x| cislo(x, "NewUptime")).filter(|v| *v > 0);
        o.verejna_ip = verejna;
        o.pravidla = Some(
            (0..64)
                .take_while(|_| Instant::now() < konec)
                .map_while(|i| zeptej(ip, p, Akce::Pravidlo(i)).as_deref().and_then(pravidlo))
                .collect(),
        );
        break;
    }
    o
}

fn pravidlo(x: &str) -> Option<Pravidlo> {
    Some(Pravidlo {
        popis: znacka(x, "NewPortMappingDescription").unwrap_or_default(),
        protokol: znacka(x, "NewProtocol")?,
        zvenku: cislo(x, "NewExternalPort")? as u16,
        kam: neprazdny(&znacka(x, "NewInternalClient")?)?,
        port: cislo(x, "NewInternalPort")? as u16,
        zapnute: znacka(x, "NewEnabled").as_deref() == Some("1"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const IP: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 1);

    #[test]
    fn popis_jen_od_odesilatele() {
        let o = b"HTTP/1.1 200 OK\r\nST: upnp:rootdevice\r\nLocation: http://192.168.1.1:49152/d.xml\r\n\r\n";
        assert_eq!(kde_popis(o, IP), Some((49152, "/d.xml".into())));
        assert_eq!(kde_popis(o, Ipv4Addr::new(192, 168, 1, 2)), None);
        assert_eq!(kde_popis(b"NOTIFY * HTTP/1.1\r\n\r\n", IP), None);
    }

    #[test]
    fn popis_smerovace() {
        let x = "<root><device><deviceType>urn:schemas-upnp-org:device:InternetGatewayDevice:1</deviceType>\
            <friendlyName>Router</friendlyName><manufacturer>ACME</manufacturer><modelName>AX</modelName><modelNumber>55</modelNumber>\
            <presentationURL>http://192.168.1.1/</presentationURL><serviceList>\
            <service><serviceType>urn:schemas-upnp-org:service:WANCommonInterfaceConfig:1</serviceType><controlURL>/c</controlURL></service>\
            <service><serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType><controlURL>http://10.9.9.9/x</controlURL></service>\
            <service><serviceType>urn:schemas-upnp-org:service:WANPPPConnection:1</serviceType><controlURL>ppp</controlURL></service>\
            </serviceList></device></root>";
        let p = popis(x, IP, 5000);
        assert_eq!(p.typ, "InternetGatewayDevice");
        assert_eq!(p.model.as_deref(), Some("AX 55"));
        assert_eq!(p.stranka, Some((80, "/".into())));
        let s = p.smerovac.unwrap();
        assert_eq!(s.citace.unwrap().1, 5000);
        // Služba mířící na jinou adresu se nepoužije.
        assert_eq!(s.pripojeni.len(), 1);
        assert_eq!(s.pripojeni[0].2, "/ppp");
    }

    // Směrovači nesmí jít nic, co mění jeho nastavení.
    #[test]
    fn akce_jen_ctou() {
        for a in [Akce::Prijato, Akce::Odeslano, Akce::Stav, Akce::VerejnaIp, Akce::Pravidlo(0)] {
            assert!(a.jmeno().starts_with("Get"), "{}", a.jmeno());
        }
    }

    #[test]
    fn pravidlo_presmerovani() {
        let x = "<a><NewRemoteHost></NewRemoteHost><NewExternalPort>25565</NewExternalPort><NewProtocol>TCP</NewProtocol>\
            <NewInternalPort>25565</NewInternalPort><NewInternalClient>192.168.1.20</NewInternalClient><NewEnabled>1</NewEnabled>\
            <NewPortMappingDescription>Minecraft</NewPortMappingDescription></a>";
        let p = pravidlo(x).unwrap();
        assert_eq!((p.zvenku, p.kam.as_str(), p.zapnute), (25565, "192.168.1.20", true));
        assert_eq!(pravidlo("<fault/>"), None);
    }
}
