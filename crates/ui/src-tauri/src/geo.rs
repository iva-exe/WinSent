//! Zem podle IP adresy pro mapu v Network.
//!
//! Hledá se v přibalené tabulce (data/geoip.bin, vyrábí ji
//! tools/mapa/geoip.mjs), takže se adresy nikomu neposílají. Tabulka se
//! nerozbaluje do paměti: dotaz ji jednou projde od začátku do konce,
//! což je kolem milisekundy, a UI si výsledky pamatuje.

use std::net::IpAddr;

static DATA: &[u8] = include_bytes!("../data/geoip.bin");

/// Adresa v jednotkách tabulky: IPv4 po /24, IPv6 po /48.
fn jednotka(ip: IpAddr) -> (bool, u64) {
    match ip {
        IpAddr::V4(a) => (false, u64::from(u32::from(a) >> 8)),
        IpAddr::V6(a) => match a.to_ipv4_mapped() {
            Some(a) => jednotka(IpAddr::V4(a)),
            None => (true, (u128::from(a) >> 80) as u64),
        },
    }
}

/// Projde jednu část tabulky a doplní odpovědi. `hledam` je seřazené
/// podle adresy. Vrací místo za částí.
fn projdi(
    data: &[u8],
    mut i: usize,
    hledam: &[(u64, usize)],
    mut nalezeno: impl FnMut(usize, u8),
) -> Option<usize> {
    let pocet = u32::from_le_bytes(data.get(i..i + 4)?.try_into().ok()?);
    i += 4;
    let mut fronta = hledam.iter().peekable();
    let (mut od, mut zem) = (0u64, 0u8);
    for _ in 0..pocet {
        let (mut krok, mut posun) = (0u64, 0u32);
        loop {
            let b = *data.get(i)?;
            i += 1;
            krok |= u64::from(b & 0x7f).checked_shl(posun)?;
            posun += 7;
            if b < 0x80 {
                break;
            }
        }
        od += krok;
        // Všechno před začátkem tohohle úseku patří do předchozího.
        while let Some((_, kam)) = fronta.next_if(|(a, _)| *a < od) {
            nalezeno(*kam, zem);
        }
        zem = *data.get(i)?;
        i += 1;
    }
    for (_, kam) in fronta {
        nalezeno(*kam, zem);
    }
    Some(i)
}

fn najdi(data: &[u8], adresy: &[String]) -> Option<Vec<Option<String>>> {
    let mut out = vec![None; adresy.len()];
    if data.get(..4)? != b"WSG1" {
        return None;
    }
    let zemi = *data.get(4)? as usize;
    let kody = data.get(5..5 + zemi * 2)?;
    let (mut v4, mut v6) = (Vec::new(), Vec::new());
    for (i, a) in adresy.iter().enumerate() {
        if let Ok(ip) = a.parse::<IpAddr>() {
            let (sest, j) = jednotka(ip);
            if sest { &mut v6 } else { &mut v4 }.push((j, i));
        }
    }
    v4.sort_unstable();
    v6.sort_unstable();
    let mut zapis = |kam: usize, zem: u8| {
        // 0 = adresa v tabulce není.
        if zem > 0 {
            let z = zem as usize * 2;
            out[kam] = kody
                .get(z..z + 2)
                .and_then(|k| std::str::from_utf8(k).ok())
                .map(str::to_string);
        }
    };
    let i = projdi(data, 5 + zemi * 2, &v4, &mut zapis)?;
    projdi(data, i, &v6, &mut zapis)?;
    Some(out)
}

/// Dvoupísmenné kódy zemí ke každé adrese; None = neznámá.
#[tauri::command(async)]
pub fn geo_zeme(adresy: Vec<String>) -> Vec<Option<String>> {
    let adresy = &adresy[..adresy.len().min(2000)];
    najdi(DATA, adresy).unwrap_or_else(|| vec![None; adresy.len()])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zem(a: &str) -> Option<String> {
        geo_zeme(vec![a.into()]).remove(0)
    }

    #[test]
    fn tabulka_je_cela_a_zna_zeme() {
        // CZ.NIC, RIPE NCC, univerzita v Tokiu.
        assert_eq!(zem("217.31.205.50").as_deref(), Some("CZ"));
        assert_eq!(zem("2001:1488:0:3::2").as_deref(), Some("CZ"));
        assert_eq!(zem("193.0.6.139").as_deref(), Some("NL"));
        assert_eq!(zem("133.11.0.1").as_deref(), Some("JP"));
        assert_eq!(zem("::ffff:217.31.205.50").as_deref(), Some("CZ"));
        assert_eq!(zem("192.168.1.1"), None);
        assert_eq!(zem("nesmysl"), None);
    }

    #[test]
    fn poradi_odpovedi_drzi() {
        let r = geo_zeme(vec![
            "217.31.205.50".into(),
            "x".into(),
            "2001:1488::1".into(),
            "133.11.0.1".into(),
            "217.31.205.50".into(),
        ]);
        let r: Vec<_> = r.iter().map(|z| z.as_deref()).collect();
        assert_eq!(r, [Some("CZ"), None, Some("CZ"), Some("JP"), Some("CZ")]);
    }

    #[test]
    fn useky_a_hranice() {
        // Země XX od 10 do 12 a YY od 200, IPv6 prázdné.
        let mut d = b"WSG1\x03--XXYY".to_vec();
        d.extend(3u32.to_le_bytes());
        d.extend([10, 1, 2, 0, 0xbc, 0x01, 2]);
        d.extend(0u32.to_le_bytes());
        let a = |n: u32| std::net::Ipv4Addr::from(n << 8).to_string();
        let r = najdi(&d, &[a(9), a(10), a(11), a(12), a(199), a(200), a(5000)]).unwrap();
        let r: Vec<_> = r.iter().map(|z| z.as_deref()).collect();
        assert_eq!(
            r,
            [None, Some("XX"), Some("XX"), None, None, Some("YY"), Some("YY")]
        );
        // Useknutá tabulka neshodí aplikaci.
        assert!(najdi(&d[..d.len() - 5], &[a(10)]).is_none());
    }
}
