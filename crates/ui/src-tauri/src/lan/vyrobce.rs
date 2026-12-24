//! Výrobce síťové karty podle MAC adresy.
//!
//! Tabulka je oficiální registr IEEE přibalený v aplikaci
//! (data/vyrobci.bin, vyrábí ji tools/vyrobci.mjs). Nerozbaluje se: dotaz
//! ji jednou projde, což je zlomek milisekundy.

static DATA: &[u8] = include_bytes!("../../data/vyrobci.bin");

fn u32le(b: &[u8], i: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?) as usize)
}

fn varint(b: &[u8], i: &mut usize) -> Option<u32> {
    let (mut v, mut posun) = (0u32, 0u32);
    loop {
        let x = *b.get(*i)?;
        *i += 1;
        v |= u32::from(x & 0x7f).checked_shl(posun)?;
        posun += 7;
        if x < 0x80 {
            return Some(v);
        }
    }
}

fn hledej(data: &'static [u8], predpona: u32) -> Option<&'static str> {
    if data.get(..4)? != b"WSV1" {
        return None;
    }
    let delka = u32le(data, 4)?;
    let jmena = data.get(8..8 + delka)?;
    let mut i = 8 + delka;
    let pocet = u32le(data, i)?;
    i += 4;
    let mut p = 0;
    for _ in 0..pocet {
        p += varint(data, &mut i)?;
        let jmeno = varint(data, &mut i)?;
        if p >= predpona {
            return (p == predpona)
                .then(|| jmena.split(|b| *b == b'\n').nth(jmeno as usize))
                .flatten()
                .and_then(|j| std::str::from_utf8(j).ok());
        }
    }
    None
}

/// Adresa, kterou si zařízení vymyslelo samo (telefony kvůli soukromí).
pub fn nahodna(mac: &[u8; 6]) -> bool {
    mac[0] & 2 != 0
}

pub fn najdi(mac: &[u8; 6]) -> Option<&'static str> {
    if nahodna(mac) {
        return None;
    }
    hledej(DATA, u32::from_be_bytes([0, mac[0], mac[1], mac[2]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zna_vyrobce() {
        assert_eq!(najdi(&[0x28, 0x6F, 0xB9, 1, 2, 3]), Some("Nokia Shanghai Bell"));
        assert_eq!(najdi(&[0xE8, 0x0A, 0xB9, 0, 0, 0]), Some("Cisco Systems"));
        // Vymyšlená adresa výrobce nemá.
        assert!(nahodna(&[0xDA, 1, 2, 3, 4, 5]));
        assert_eq!(najdi(&[0xDA, 1, 2, 3, 4, 5]), None);
    }
}
