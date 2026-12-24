//! NetBIOS (NBSTAT): jméno a skupina počítačů s Windows a sdílených disků.

use super::text::neprazdny;

/// Dotaz „řekni všechna svoje jména“ (RFC 1002, 4.2.17).
pub fn dotaz() -> Vec<u8> {
    let mut b = vec![0x57, 0x53, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0x20];
    // Hvězdička doplněná nulami, každý půlbajt jako písmeno A–P.
    b.extend(b"CK");
    b.extend([b'A'; 30]);
    b.extend([0, 0, 0x21, 0, 1]);
    b
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Jmena {
    pub pocitac: Option<String>,
    pub skupina: Option<String>,
    /// Sdílí soubory nebo tiskárny.
    pub sdili: bool,
}

pub fn rozbor(b: &[u8]) -> Option<Jmena> {
    if b.get(..2)? != [0x57, 0x53] || b.get(2)? & 0x80 == 0 {
        return None;
    }
    // Hlavička 12, jméno 34, typ, třída, platnost, délka = 56 bajtů.
    let pocet = *b.get(56)? as usize;
    let mut j = Jmena::default();
    for i in 0..pocet {
        let Some(r) = b.get(57 + i * 18..57 + (i + 1) * 18) else { break };
        let skupina = r[16] & 0x80 != 0;
        let text = || neprazdny(&String::from_utf8_lossy(&r[..15]));
        match (r[15], skupina) {
            (0x00, false) => j.pocitac = j.pocitac.or_else(text),
            (0x00, true) => j.skupina = j.skupina.or_else(text),
            (0x20, false) => j.sdili = true,
            _ => {}
        }
    }
    Some(j)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cte_jmeno_a_skupinu() {
        assert_eq!(dotaz().len(), 50);
        let mut b = vec![0x57, 0x53, 0x84, 0];
        b.resize(56, 0);
        b.push(3);
        for (j, druh, priznak) in [("PC-DILNA", 0u8, 0x04u8), ("WORKGROUP", 0, 0x84), ("PC-DILNA", 0x20, 0x04)] {
            let mut n = [b' '; 15];
            n[..j.len()].copy_from_slice(j.as_bytes());
            b.extend(n);
            b.extend([druh, priznak, 0]);
        }
        let j = rozbor(&b).unwrap();
        assert_eq!(j, Jmena { pocitac: Some("PC-DILNA".into()), skupina: Some("WORKGROUP".into()), sdili: true });
        for i in 0..b.len() {
            rozbor(&b[..i]);
        }
    }
}
