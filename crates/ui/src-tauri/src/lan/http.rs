//! Malý HTTP klient pro zařízení v místní síti.
//!
//! Vědomě bez knihovny a bez přesměrování: spojí se jen s adresou, kterou
//! dostane, a z odpovědi vezme nejvýš [`STROP`] bajtů. Kam se smí,
//! hlídá volající (jen adresa zařízení, které se samo ohlásilo).

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

const STROP: usize = 256 * 1024;
const SPOJENI: Duration = Duration::from_millis(1500);
const CELKEM: Duration = Duration::from_secs(4);

/// Cesta v URL jen z bezpečných znaků, ať se do požadavku nedá propašovat
/// další řádek.
fn cesta_ok(c: &str) -> bool {
    c.starts_with('/') && c.len() < 512 && c.bytes().all(|b| (0x21..0x7f).contains(&b) && !b"\"<>\\^`{|}".contains(&b))
}

/// `http://1.2.3.4:80/cesta` → (adresa, port, cesta). Jiný tvar None:
/// jméno serveru by se muselo překládat a mohlo by vést kamkoli.
pub fn url(u: &str) -> Option<(Ipv4Addr, u16, String)> {
    let u = u.trim();
    let zbytek = u.get(..7).filter(|p| p.eq_ignore_ascii_case("http://")).map(|_| &u[7..])?;
    let (host, cesta) = match zbytek.find('/') {
        Some(i) => (&zbytek[..i], &zbytek[i..]),
        None => (zbytek, "/"),
    };
    let (ip, port) = match host.split_once(':') {
        Some((ip, p)) => (ip, p.parse().ok().filter(|p| *p != 0)?),
        None => (host, 80),
    };
    cesta_ok(cesta).then_some(())?;
    Some((ip.parse().ok()?, port, cesta.to_string()))
}

/// Odkaz z popisu zařízení (relativní, nebo úplný na tutéž adresu).
pub fn vuci(ip: Ipv4Addr, port: u16, odkaz: &str) -> Option<(u16, String)> {
    let odkaz = odkaz.trim();
    if let Some((i, p, c)) = url(odkaz) {
        return (i == ip).then_some((p, c));
    }
    if odkaz.contains("://") {
        return None;
    }
    let c = if odkaz.starts_with('/') { odkaz.to_string() } else { format!("/{odkaz}") };
    cesta_ok(&c).then_some((port, c))
}

pub struct Dotaz<'a> {
    pub metoda: &'static str,
    pub cesta: &'a str,
    /// Hotové řádky hlaviček zakončené \r\n.
    pub hlavicky: String,
    pub telo: &'a str,
}

/// Pošle požadavek a vrátí tělo odpovědi 200.
pub fn posli(ip: Ipv4Addr, port: u16, d: &Dotaz) -> Option<String> {
    telo(&prenes(ip, port, d)?)
}

fn prenes(ip: Ipv4Addr, port: u16, d: &Dotaz) -> Option<Vec<u8>> {
    if !cesta_ok(d.cesta) {
        return None;
    }
    let konec = Instant::now() + CELKEM;
    let mut s = TcpStream::connect_timeout(&SocketAddr::from((ip, port)), SPOJENI).ok()?;
    s.set_write_timeout(Some(SPOJENI)).ok()?;
    let zprava = format!(
        "{} {} HTTP/1.1\r\nHost: {ip}:{port}\r\nConnection: close\r\nContent-Length: {}\r\n{}\r\n{}",
        d.metoda,
        d.cesta,
        d.telo.len(),
        d.hlavicky,
        d.telo
    );
    s.write_all(zprava.as_bytes()).ok()?;
    let mut b = Vec::new();
    let mut kus = [0u8; 8192];
    while b.len() < STROP {
        let zbyva = konec.saturating_duration_since(Instant::now());
        if zbyva.is_zero() {
            break;
        }
        s.set_read_timeout(Some(zbyva)).ok()?;
        match s.read(&mut kus) {
            Ok(0) | Err(_) => break,
            Ok(n) => b.extend_from_slice(&kus[..n]),
        }
        if hotovo(&b) {
            break;
        }
    }
    Some(b)
}

pub fn get(ip: Ipv4Addr, port: u16, cesta: &str) -> Option<String> {
    posli(ip, port, &Dotaz { metoda: "GET", cesta, hlavicky: String::new(), telo: "" })
}

/// Úvodní stránka, a když je pod heslem, jak se u něj zařízení jmenuje.
pub fn uvod(ip: Ipv4Addr, port: u16) -> (Option<String>, Option<String>) {
    let d = Dotaz { metoda: "GET", cesta: "/", hlavicky: String::new(), telo: "" };
    let Some(b) = prenes(ip, port, &d) else { return (None, None) };
    (telo(&b), oblast(&b))
}

/// WWW-Authenticate: Basic realm="IP Camera" → IP Camera
fn oblast(b: &[u8]) -> Option<String> {
    let (h, _) = hlavicky(b)?;
    let z = h.find("www-authenticate:").and_then(|i| Some(i + h[i..].lines().next()?.find("realm=\"")? + 7))?;
    // Hlavičky jsou zmenšené po bajtech, místo v původních sedí.
    let puvodni = String::from_utf8_lossy(b.get(z..)?);
    super::text::neprazdny(puvodni.split(['"', '\r', '\n']).next()?)
}

/// Hlavičky malými písmeny a místo, kde začíná tělo.
fn hlavicky(b: &[u8]) -> Option<(String, usize)> {
    let i = b.windows(4).position(|w| w == b"\r\n\r\n")?;
    Some((String::from_utf8_lossy(&b[..i]).to_ascii_lowercase(), i + 4))
}

fn delka(h: &str) -> Option<usize> {
    h.lines().find_map(|l| l.strip_prefix("content-length:"))?.trim().parse().ok()
}

/// Je odpověď celá? Zařízení, která spojení nezavřou, by jinak čekala
/// až na časový limit.
fn hotovo(b: &[u8]) -> bool {
    let Some((h, i)) = hlavicky(b) else { return false };
    match delka(&h) {
        Some(d) => b.len() - i >= d,
        None => h.contains("transfer-encoding: chunked") && b.ends_with(b"0\r\n\r\n"),
    }
}

fn telo(b: &[u8]) -> Option<String> {
    let (h, i) = hlavicky(b)?;
    if h.lines().next()?.split_whitespace().nth(1) != Some("200") {
        return None;
    }
    let mut t = &b[i..];
    if !h.contains("transfer-encoding: chunked") {
        let d = delka(&h).unwrap_or(t.len()).min(t.len());
        return Some(String::from_utf8_lossy(&t[..d]).into_owned());
    }
    let mut out = Vec::new();
    while let Some(r) = t.windows(2).position(|w| w == b"\r\n") {
        let n = std::str::from_utf8(&t[..r]).ok()?.split(';').next()?.trim();
        let n = usize::from_str_radix(n, 16).ok()?;
        t = &t[r + 2..];
        if n == 0 {
            break;
        }
        out.extend_from_slice(&t[..n.min(t.len())]);
        // Useknutý kus: vezme se, co došlo.
        let Some(dal) = n.checked_add(2).and_then(|n| t.get(n..)) else { break };
        t = dal;
    }
    Some(String::from_utf8_lossy(&out).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jmeno_u_hesla() {
        let o = |s: &str| oblast(s.as_bytes());
        assert_eq!(o("HTTP/1.1 401 X\r\nServer: a\r\nWWW-Authenticate: Basic realm=\"IP Camera\"\r\n\r\n").as_deref(), Some("IP Camera"));
        assert_eq!(o("HTTP/1.1 401 X\r\nWWW-Authenticate: Basic\r\nX: realm=\"ne\"\r\n\r\n"), None);
        assert_eq!(o("HTTP/1.1 401 X\r\nwww-authenticate: basic realm=\""), None);
    }

    #[test]
    fn jen_adresa_a_bezpecna_cesta() {
        assert_eq!(url("http://192.168.1.1:5000/a.xml?x=1"), Some((Ipv4Addr::new(192, 168, 1, 1), 5000, "/a.xml?x=1".into())));
        assert_eq!(url("HTTP://10.0.0.1"), Some((Ipv4Addr::new(10, 0, 0, 1), 80, "/".into())));
        for u in ["https://10.0.0.1/", "http://example.com/", "http://10.0.0.1/a b", "http://10.0.0.1/\r\nX: y", "http://10.0.0.1:0/", "http://a@10.0.0.1/", "ftp://1.1.1.1/", "é", ""] {
            assert_eq!(url(u), None, "{u}");
        }
        let ip = Ipv4Addr::new(10, 0, 0, 1);
        assert_eq!(vuci(ip, 80, "ctl/IPConn"), Some((80, "/ctl/IPConn".into())));
        assert_eq!(vuci(ip, 80, "http://10.0.0.1:81/x"), Some((81, "/x".into())));
        assert_eq!(vuci(ip, 80, "http://10.0.0.2/x"), None);
        assert_eq!(vuci(ip, 80, "https://10.0.0.1/x"), None);
    }

    #[test]
    fn telo_odpovedi() {
        assert_eq!(telo(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabcdef").as_deref(), Some("abc"));
        assert_eq!(telo(b"HTTP/1.1 302 Found\r\n\r\nx"), None);
        let ch = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2;x\r\nde\r\n0\r\n\r\n";
        assert!(hotovo(ch));
        assert_eq!(telo(ch).as_deref(), Some("abcde"));
        for i in 0..ch.len() {
            telo(&ch[..i]);
            hotovo(&ch[..i]);
        }
        // Obří délka kusu nepřeteče.
        telo(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nffffffffffffffff\r\nabc");
    }
}
