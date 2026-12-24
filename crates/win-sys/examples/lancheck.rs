//! Kontrola čtení místní sítě (adresy zkrácené).
use std::time::Instant;
fn main() {
    for _ in 0..3 {
        let t = Instant::now();
        let s = win_sys::lan::site();
        println!("site {s:?} za {:?}", t.elapsed());
    }
    let t = Instant::now();
    let _ = (win_sys::ipcfg::adapters(), win_sys::lan::sousede());
    println!("adaptéry a sousedé za {:?}", t.elapsed());
    for skoku in 1..=5 {
        let o = win_sys::lan::ping_ttl(std::net::Ipv4Addr::new(1, 1, 1, 1), 1000, skoku);
        println!("skok {skoku}: {:?}", o.map(|o| (o.cil, o.kdo.is_private(), o.ms)));
    }
    let a = win_sys::ipcfg::adapters();
    for a in &a {
        println!("{} idx {} metr {} up {} v4 {:?} dhcp {:?} guid {}", a.name, a.index, a.metrika, a.up, a.v4, a.dhcp_server, a.guid);
    }
    let s = win_sys::lan::sousede();
    for x in &s {
        println!("{:?} {} {:02X?} {}", x.rozhrani, x.ip, &x.mac[..3], x.dosazitelny);
    }
    let Some((ja, _)) = a.iter().find(|a| a.up && !a.gateways.is_empty()).and_then(|a| a.v4.first().copied()) else { return };
    for x in &s {
        if let std::net::IpAddr::V4(ip) = x.ip {
            let t = Instant::now();
            let m = win_sys::lan::arp(ip, ja).is_some();
            let ta = t.elapsed();
            println!("{ip} arp {m} {ta:?} ping {:?}", win_sys::lan::ping(ip, 800));
        }
    }
    let t = Instant::now();
    let o = ja.octets();
    let vol = std::net::Ipv4Addr::new(o[0], o[1], o[2], 251);
    println!("prázdná {vol}: {:?} za {:?}", win_sys::lan::arp(vol, ja).is_some(), t.elapsed());
}
