//! Čtecí příkazy pro disky, které zdraví přes dotazy Windows nevydají:
//! disky za USB řadičem (SAT) a prahy SMART u SATA.
//!
//! Handle s právem zápisu tu vyžadují Windows i pro čtení, proto se ven
//! nedostane nic než uzavřený výčet [`Cteni`]. Každá jeho položka je
//! příkaz, který z disku jen čte; nic jiného tenhle modul neumí poslat
//! a surový příkaz zvenčí předat nejde. Totéž pravidlo jako u pawnio.rs.

use std::ffi::c_void;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::IO::DeviceIoControl;

const IOCTL_SCSI_PASS_THROUGH: u32 = 0x0004_D004;
const IOCTL_ATA_PASS_THROUGH: u32 = 0x0004_D02C;
/// Déle se na odpověď nečeká. Disk, který neodpoví, se už znovu neptá.
const LIMIT_S: u32 = 5;
const SEKTOR: usize = 512;
const SENSE: usize = 32;

/// Všechno, co se smí disku poslat. Žádný zápis, test ani nastavení.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cteni {
    /// IDENTIFY DEVICE — model, firmware, otáčky, schopnosti.
    Identita,
    /// SMART READ DATA — tabulka atributů.
    SmartData,
    /// SMART READ THRESHOLDS — prahy výrobce k atributům.
    SmartPrahy,
    /// READ LOG EXT, log 04h (statistiky disku), strana 1–7.
    Statistiky(u8),
    /// CHECK POWER MODE — spí disk? Sám ho neprobudí.
    Napajeni,
}

/// Registry ATA příkazu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Registry {
    prikaz: u8,
    vlastnosti: u8,
    /// Dolní trojice LBA: nízký, střední, vysoký bajt.
    lba: [u8; 3],
    /// 48bitový příkaz.
    ext: bool,
    /// Vrací sektor dat.
    data: bool,
}

impl Cteni {
    fn registry(self) -> Registry {
        let r = |prikaz, vlastnosti, lba, ext, data| Registry { prikaz, vlastnosti, lba, ext, data };
        match self {
            Cteni::Identita => r(0xEC, 0, [0, 0, 0], false, true),
            Cteni::SmartData => r(0xB0, 0xD0, [0, 0x4F, 0xC2], false, true),
            Cteni::SmartPrahy => r(0xB0, 0xD1, [0, 0x4F, 0xC2], false, true),
            Cteni::Statistiky(strana) => r(0x2F, 0, [0x04, strana, 0], true, true),
            Cteni::Napajeni => r(0xE5, 0, [0, 0, 0], false, false),
        }
    }

    /// CDB příkazu ATA PASS-THROUGH (16) podle SAT.
    fn cdb(self) -> [u8; 16] {
        let r = self.registry();
        let mut c = [0u8; 16];
        c[0] = 0x85;
        // Protokol: 4 = PIO čtení, 3 = bez dat. Zápisové protokoly tu nejsou.
        c[1] = (if r.data { 4 } else { 3 }) << 1 | r.ext as u8;
        // Data: směr z disku, délka v sektorech. Bez dat: vrať registry.
        c[2] = if r.data { 0x0E } else { 0x20 };
        c[4] = r.vlastnosti;
        c[6] = r.data as u8;
        c[8] = r.lba[0];
        c[10] = r.lba[1];
        c[12] = r.lba[2];
        c[14] = r.prikaz;
        c
    }
}

#[repr(C)]
#[derive(Default)]
struct ScsiPassThrough {
    length: u16,
    scsi_status: u8,
    path_id: u8,
    target_id: u8,
    lun: u8,
    cdb_length: u8,
    sense_length: u8,
    data_in: u8,
    data_length: u32,
    timeout: u32,
    data_offset: usize,
    sense_offset: u32,
    cdb: [u8; 16],
}

#[repr(C)]
struct SatZadost {
    spt: ScsiPassThrough,
    sense: [u8; SENSE],
    data: [u8; SEKTOR],
}

#[repr(C)]
#[derive(Default)]
struct AtaPassThrough {
    length: u16,
    flags: u16,
    path_id: u8,
    target_id: u8,
    lun: u8,
    rezerva: u8,
    data_length: u32,
    timeout: u32,
    rezerva2: u32,
    data_offset: usize,
    predchozi: [u8; 8],
    registry: [u8; 8],
}

#[repr(C)]
struct AtaZadost {
    apt: AtaPassThrough,
    data: [u8; SEKTOR],
}

/// Pošle požadavek a vrátí ho vyplněný odpovědí.
///
/// # Safety
/// `T` musí být struktura, kterou `kod` bere i vrací (METHOD_BUFFERED).
unsafe fn posli<T>(h: HANDLE, kod: u32, z: &mut T) -> bool {
    let n = std::mem::size_of::<T>() as u32;
    let p = z as *mut T as *mut c_void;
    let mut vraceno = 0u32;
    DeviceIoControl(h, kod, Some(p as *const c_void), n, Some(p), n, Some(&mut vraceno), None).is_ok()
}

fn sat(h: HANDLE, co: Cteni) -> Option<SatZadost> {
    let data = co.registry().data;
    let mut z = SatZadost {
        spt: ScsiPassThrough {
            length: std::mem::size_of::<ScsiPassThrough>() as u16,
            cdb_length: 16,
            sense_length: SENSE as u8,
            // SCSI_IOCTL_DATA_IN = 1, UNSPECIFIED = 2; směr k disku (0) nikdy.
            data_in: if data { 1 } else { 2 },
            data_length: if data { SEKTOR as u32 } else { 0 },
            timeout: LIMIT_S,
            data_offset: std::mem::offset_of!(SatZadost, data),
            sense_offset: std::mem::offset_of!(SatZadost, sense) as u32,
            cdb: co.cdb(),
            ..Default::default()
        },
        sense: [0; SENSE],
        data: [0; SEKTOR],
    };
    // SAFETY: SatZadost začíná SCSI_PASS_THROUGH a posuny míří dovnitř ní.
    unsafe { posli(h, IOCTL_SCSI_PASS_THROUGH, &mut z) }.then_some(z)
}

/// Sektor dat od disku za USB řadičem.
pub(crate) fn sat_sektor(h: HANDLE, co: Cteni) -> Option<[u8; SEKTOR]> {
    let z = sat(h, co)?;
    (z.spt.scsi_status == 0 && z.spt.data_length as usize == SEKTOR && z.data.iter().any(|&b| b != 0))
        .then_some(z.data)
}

/// Spí disk za USB řadičem? None = řadič to neprozradí.
pub(crate) fn sat_spi(h: HANDLE) -> Option<bool> {
    spi_ze_sense(&sat(h, Cteni::Napajeni)?.sense)
}

/// Registry disku ze sense: (stav, počet sektorů). Počet nese režim.
fn spi_ze_sense(s: &[u8]) -> Option<bool> {
    let (stav, pocet) = match s.first()? & 0x7F {
        // Popisný tvar: ATA Status Return na bajtu 8.
        0x72 if *s.get(8)? == 0x09 => (*s.get(21)?, *s.get(13)?),
        // Pevný tvar (SAT-2), poznaný podle ASC/ASCQ 00h/1Dh.
        0x70 if (*s.get(12)?, *s.get(13)?) == (0x00, 0x1D) => (*s.get(4)?, *s.get(6)?),
        _ => return None,
    };
    // Platí jen s DRDY a bez ERR a DF: řadič, který registry nevyplní,
    // by jinak vypadal jako věčně spící disk.
    if stav & 0x61 != 0x40 {
        return None;
    }
    // 00h a 01h = standby, zbytek (80h idle, FFh aktivní) se točí.
    Some(matches!(pocet, 0x00 | 0x01))
}

/// Sektor dat přímo od SATA disku.
pub(crate) fn ata_sektor(h: HANDLE, co: Cteni) -> Option<[u8; SEKTOR]> {
    let r = co.registry();
    if !r.data || r.ext {
        return None;
    }
    let mut z = AtaZadost {
        apt: AtaPassThrough {
            length: std::mem::size_of::<AtaPassThrough>() as u16,
            // ATA_FLAGS_DRDY_REQUIRED | ATA_FLAGS_DATA_IN; DATA_OUT nikdy.
            flags: 0x01 | 0x02,
            data_length: SEKTOR as u32,
            timeout: LIMIT_S,
            data_offset: std::mem::offset_of!(AtaZadost, data),
            registry: [r.vlastnosti, 1, r.lba[0], r.lba[1], r.lba[2], 0, r.prikaz, 0],
            ..Default::default()
        },
        data: [0; SEKTOR],
    };
    // SAFETY: AtaZadost začíná ATA_PASS_THROUGH_EX a posun míří dovnitř ní.
    let ok = unsafe { posli(h, IOCTL_ATA_PASS_THROUGH, &mut z) };
    // Stav: ERR (bit 0) nebo DF (bit 5) = disk příkaz odmítl.
    (ok && z.apt.registry[6] & 0x21 == 0 && z.data.iter().any(|&b| b != 0)).then_some(z.data)
}

#[cfg(test)]
mod tests {
    use super::*;

    const VSE: [Cteni; 7] = [
        Cteni::Identita,
        Cteni::SmartData,
        Cteni::SmartPrahy,
        Cteni::Statistiky(1),
        Cteni::Statistiky(5),
        Cteni::Statistiky(7),
        Cteni::Napajeni,
    ];

    // Bezpečnostní brána: ven smí jen tyhle příkazy, žádný zápisový.
    #[test]
    fn posilaji_se_jen_cteci_prikazy() {
        for c in VSE {
            let r = c.registry();
            assert!([0xEC, 0xB0, 0x2F, 0xE5].contains(&r.prikaz), "{c:?}");
            if r.prikaz == 0xB0 {
                assert!([0xD0, 0xD1].contains(&r.vlastnosti), "{c:?}");
            }
            let cdb = c.cdb();
            assert_eq!(cdb[0], 0x85);
            let protokol = (cdb[1] >> 1) & 0xF;
            assert!(protokol == 3 || protokol == 4, "{c:?}: protokol {protokol}");
            if r.data {
                assert_eq!(cdb[2] & 0x08, 0x08, "{c:?}: směr musí být z disku");
            }
        }
    }

    #[test]
    fn struktury_maji_rozlozeni_windows() {
        assert_eq!(std::mem::size_of::<ScsiPassThrough>(), 56);
        assert_eq!(std::mem::offset_of!(ScsiPassThrough, data_offset), 24);
        assert_eq!(std::mem::offset_of!(ScsiPassThrough, cdb), 36);
        assert_eq!(std::mem::size_of::<AtaPassThrough>(), 48);
        assert_eq!(std::mem::offset_of!(AtaPassThrough, data_offset), 24);
        assert_eq!(std::mem::offset_of!(AtaPassThrough, registry), 40);
    }

    #[test]
    fn rezim_spanku_ze_sense() {
        let mut s = [0u8; SENSE];
        assert_eq!(spi_ze_sense(&s), None);
        (s[0], s[8], s[9]) = (0x72, 0x09, 0x0C);
        // Nevyplněné registry nejsou spánek.
        assert_eq!(spi_ze_sense(&s), None);
        s[21] = 0x50;
        assert_eq!(spi_ze_sense(&s), Some(true));
        s[13] = 0xFF;
        assert_eq!(spi_ze_sense(&s), Some(false));
        s[21] = 0x51; // ERR: příkaz odmítnut
        assert_eq!(spi_ze_sense(&s), None);
        // Pevný tvar.
        let mut s = [0u8; SENSE];
        (s[0], s[4], s[13]) = (0x70, 0x50, 0x1D);
        assert_eq!(spi_ze_sense(&s), Some(true));
        s[6] = 0x80;
        assert_eq!(spi_ze_sense(&s), Some(false));
        s[13] = 0;
        assert_eq!(spi_ze_sense(&s), None);
    }
}
