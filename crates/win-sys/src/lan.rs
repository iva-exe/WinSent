//! Zařízení v místní síti: tabulka sousedů, dotaz ARP, odezva a druh
//! sítě podle Windows. Jen čtení — ptá se, nic nenastavuje.
//!
//! Volá to aplikace pod uživatelem, ne služba: práva správce k tomu
//! nejsou potřeba.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use windows::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetIpNetTable2, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, SendARP,
    ICMP_ECHO_REPLY, IP_OPTION_INFORMATION, MIB_IPNET_TABLE2,
};
use windows::Win32::Networking::NetworkListManager::{INetworkListManager, NetworkListManager};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

pub type Mac = [u8; 6];

/// Jeden řádek tabulky sousedů (ARP u IPv4, NDP u IPv6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Soused {
    /// Index rozhraní, na kterém soused je.
    pub rozhrani: u32,
    pub ip: IpAddr,
    pub mac: Mac,
    /// Windows s ním v posledních vteřinách opravdu mluvily.
    pub dosazitelny: bool,
}

/// Sousedé, které Windows právě znají. Nic se neposílá.
pub fn sousede() -> Vec<Soused> {
    let mut out = Vec::new();
    let mut t: *mut MIB_IPNET_TABLE2 = std::ptr::null_mut();
    // SAFETY: tabulku alokuje API, čte se v mezích NumEntries a uvolní
    // se párovým FreeMibTable.
    unsafe {
        if GetIpNetTable2(AF_UNSPEC, &mut t).is_err() || t.is_null() {
            return out;
        }
        let radky = std::slice::from_raw_parts((*t).Table.as_ptr(), (*t).NumEntries as usize);
        for r in radky {
            // Stav: 0 nedosažitelný, 1 nedokončený, 2 zkouší se, 3 čeká,
            // 4 starší, 5 dosažitelný, 6 trvalý (vysílání a skupiny).
            if r.PhysicalAddressLength != 6 || !(2..=5).contains(&r.State.0) {
                continue;
            }
            let mut mac = [0u8; 6];
            mac.copy_from_slice(&r.PhysicalAddress[..6]);
            // Nuly a skupinové adresy nejsou zařízení.
            if mac == [0; 6] || mac[0] & 1 != 0 {
                continue;
            }
            let rodina = r.Address.si_family;
            let ip = if rodina == AF_INET {
                IpAddr::V4(Ipv4Addr::from(u32::from_be(r.Address.Ipv4.sin_addr.S_un.S_addr)))
            } else if rodina == AF_INET6 {
                IpAddr::V6(Ipv6Addr::from(r.Address.Ipv6.sin6_addr.u.Byte))
            } else {
                continue;
            };
            if ip.is_multicast() || ip.is_unspecified() {
                continue;
            }
            out.push(Soused { rozhrani: r.InterfaceIndex, ip, mac, dosazitelny: r.State.0 == 5 });
        }
        FreeMibTable(t as *const _);
    }
    out
}

/// Zeptá se v místní síti, kdo má danou adresu. Bez odpovědi čeká kolem
/// tří vteřin.
pub fn arp(ip: Ipv4Addr, odkud: Ipv4Addr) -> Option<Mac> {
    let mut mac = [0u8; 8];
    let mut delka = mac.len() as u32;
    // SAFETY: buffer má hlášenou velikost.
    let rc = unsafe {
        SendARP(
            u32::from(ip).to_be(),
            u32::from(odkud).to_be(),
            mac.as_mut_ptr() as *mut _,
            &mut delka,
        )
    };
    if rc != 0 || delka != 6 {
        return None;
    }
    let mut m = [0u8; 6];
    m.copy_from_slice(&mac[..6]);
    (m != [0; 6]).then_some(m)
}

/// Odezva v milisekundách; None = neodpovědělo.
pub fn ping(ip: Ipv4Addr, cekat_ms: u32) -> Option<f32> {
    ping_ttl(ip, cekat_ms, 128).filter(|o| o.cil).map(|o| o.ms)
}

/// Kdo se na ping ozval.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Odezva {
    pub kdo: Ipv4Addr,
    /// Odpověděl cíl; jinak směrovač, u kterého došel počet skoků.
    pub cil: bool,
    pub ms: f32,
    /// Kolik skoků odpovědi zbývá. V místní síti je to hodnota, se
    /// kterou ji zařízení poslalo, a ta prozradí jeho systém.
    pub ttl: u8,
}

/// Ping, který dojde nejvýš přes `skoku` směrovačů. Zastaví-li se
/// cestou, odpoví ten, u kterého skončil — tak se pozná první směrovač
/// poskytovatele.
pub fn ping_ttl(ip: Ipv4Addr, cekat_ms: u32, skoku: u8) -> Option<Odezva> {
    const TTL_VYPRSELO: u32 = 11013;
    let volby = IP_OPTION_INFORMATION { Ttl: skoku, ..Default::default() };
    // SAFETY: handle se zavírá na všech cestách; odpověď se čte jen
    // z bufferu, který API vyplnilo, a jen když hlásí aspoň jednu.
    unsafe {
        let h = IcmpCreateFile().ok()?;
        let data = [0x57u8; 32];
        // u64 kvůli zarovnání ICMP_ECHO_REPLY.
        let mut buf = [0u64; 32];
        let t = std::time::Instant::now();
        let n = IcmpSendEcho(
            h,
            u32::from(ip).to_be(),
            data.as_ptr() as *const _,
            data.len() as u16,
            Some(&volby),
            buf.as_mut_ptr() as *mut _,
            std::mem::size_of_val(&buf) as u32,
            cekat_ms,
        );
        let trvalo = t.elapsed().as_secs_f32() * 1000.0;
        let _ = IcmpCloseHandle(h);
        if n == 0 {
            return None;
        }
        let r = &*(buf.as_ptr() as *const ICMP_ECHO_REPLY);
        if r.Status != 0 && r.Status != TTL_VYPRSELO {
            return None;
        }
        // Windows měří po celých milisekundách a doma je odezva kratší.
        Some(Odezva {
            kdo: Ipv4Addr::from(u32::from_be(r.Address)),
            cil: r.Status == 0,
            ttl: r.Options.Ttl,
            ms: if r.RoundTripTime < 2 { trvalo } else { r.RoundTripTime as f32 },
        })
    }
}

/// Síť, jak ji znají Windows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SitWindows {
    /// GUID adaptéru, přes který je připojená.
    pub adapter: String,
    /// Stálé označení sítě; jiná Wi-Fi má jiné, i když přidělí tutéž adresu.
    pub id: String,
    pub jmeno: String,
    /// 0 veřejná, 1 soukromá, 2 doménová.
    pub druh: i32,
}

pub fn site() -> Vec<SitWindows> {
    crate::wic::init_com_for_thread();
    let mut out = Vec::new();
    // SAFETY: běžné COM volání; objekty uvolní Drop.
    unsafe {
        let Ok(m) = CoCreateInstance::<_, INetworkListManager>(&NetworkListManager, None, CLSCTX_ALL)
        else {
            return out;
        };
        let Ok(vycet) = m.GetNetworkConnections() else { return out };
        for _ in 0..32 {
            let mut c = [None];
            let mut n = 0u32;
            if vycet.Next(&mut c, Some(&mut n)).is_err() || n == 0 {
                break;
            }
            let Some(c) = c[0].take() else { break };
            let (Ok(id), Ok(sit)) = (c.GetAdapterId(), c.GetNetwork()) else { continue };
            let jmeno = sit.GetName().map(|n| n.to_string()).unwrap_or_default();
            let druh = sit.GetCategory().map(|k| k.0).unwrap_or(0);
            out.push(SitWindows {
                adapter: format!("{{{id:?}}}"),
                id: sit.GetNetworkId().map(|g| format!("{g:?}")).unwrap_or_default(),
                jmeno,
                druh,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sousede_jsou_zarizeni() {
        for s in sousede() {
            assert_eq!(s.mac[0] & 1, 0, "skupinová adresa: {s:?}");
            assert!(!s.ip.is_multicast());
        }
    }

    // Smyčka odpovídá vždycky a bez sítě.
    #[test]
    fn ping_na_sebe() {
        let ms = ping(Ipv4Addr::LOCALHOST, 1000).expect("smyčka neodpověděla");
        assert!((0.0..1000.0).contains(&ms));
    }
}
