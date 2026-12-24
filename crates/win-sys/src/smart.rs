//! Zdraví disků (SPEC kap. 11.1) — jen čtení.
//!
//! NVMe: health log a identita přes IOCTL_STORAGE_QUERY_PROPERTY.
//! SATA: atributy SMART přes IOCTL_STORAGE_PREDICT_FAILURE, identita
//! a statistiky týmž dotazem jako NVMe. Obojí s handlem BEZ práv, přes
//! který na disk zapsat nejde. USB a prahy SATA viz smartcmd.rs.
//!
//! Disk se kvůli měření nebudí: vypnutý se přeskočí a točivý disk, na
//! kterém od minula nikdo nečetl ani nezapisoval, se nechá být (jinak
//! by mu dotazy oddalovaly uspání). Platí pak poslední hodnoty a jejich
//! čas. Co disk nehlásí, zůstává None — nic se nedopočítává odhadem.

use std::collections::HashMap;
use std::ffi::c_void;
use std::time::{Duration, Instant};

use core_types::proc::{DiskHealthRow, DiskOddil, SmartAtribut};
use windows::core::{BOOL, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Power::GetDevicePowerState;
use windows::Win32::System::IO::DeviceIoControl;

use crate::smartcmd::{ata_sektor, sat_sektor, sat_spi, Cteni};

const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
const IOCTL_STORAGE_PREDICT_FAILURE: u32 = 0x002D_1100;
const IOCTL_STORAGE_GET_DEVICE_NUMBER: u32 = 0x002D_1080;
const IOCTL_DISK_GET_DRIVE_LAYOUT_EX: u32 = 0x0007_0050;
const IOCTL_DISK_GET_DRIVE_GEOMETRY_EX: u32 = 0x0007_00A0;
const IOCTL_DISK_PERFORMANCE: u32 = 0x0007_0020;

/// Statistiky disku (celkem zapsáno…) se mění pomalu.
const STATISTIKY_PO: Duration = Duration::from_secs(600);
/// Kolikrát po sobě smí disk neodpovědět, než se nechá být.
const POKUSU: u8 = 3;
/// Za jak dlouho se zkusí znovu disk, který dřív odpovídal.
const ZNOVU_PO: Duration = Duration::from_secs(3600);
/// Druhá a poslední šance USB disku, který napoprvé neodpověděl: mohl se
/// teprve roztáčet.
const DRUHA_SANCE: Duration = Duration::from_secs(300);
/// Příkaz přes USB, který trvá takhle dlouho, narazil na časový limit.
const ZASEKNUTI: Duration = Duration::from_secs(3);

/// Stav disku v [`DiskHealthRow::stav`].
pub const STAV_NEZNAMY: u8 = 0;
pub const STAV_OK: u8 = 1;
pub const STAV_POZOR: u8 = 2;
pub const STAV_SPATNY: u8 = 3;

// ── přístup k disku ──────────────────────────────────────────────

struct Otevreny(HANDLE);

impl Drop for Otevreny {
    fn drop(&mut self) {
        // SAFETY: handle jsme otevřeli my.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn otevri_cestu(cesta: &str, prava: u32) -> Option<Otevreny> {
    let s: Vec<u16> = cesta.encode_utf16().chain([0]).collect();
    // SAFETY: nul-ukončená cesta; handle zavře Drop.
    unsafe {
        CreateFileW(
            PCWSTR(s.as_ptr()),
            prava,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    }
    .ok()
    .map(Otevreny)
}

fn otevri(index: u32) -> Option<Otevreny> {
    otevri_cestu(&format!(r"\\.\PhysicalDrive{index}"), 0)
}

/// Jen pro příkazy ze smartcmd.rs — Windows je bez práva zápisu odmítnou.
fn otevri_pro_prikazy(index: u32) -> Option<Otevreny> {
    otevri_cestu(&format!(r"\\.\PhysicalDrive{index}"), (GENERIC_READ | GENERIC_WRITE).0)
}

/// IOCTL s bufferem; vrátí jen skutečně zapsané bajty.
fn ioctl(h: &Otevreny, kod: u32, vstup: &[u8], vystup: usize) -> Option<Vec<u8>> {
    let mut out = vec![0u8; vystup];
    let mut n = 0u32;
    // SAFETY: oba buffery žijí po dobu volání a délky sedí.
    unsafe {
        DeviceIoControl(
            h.0,
            kod,
            (!vstup.is_empty()).then_some(vstup.as_ptr() as *const c_void),
            vstup.len() as u32,
            Some(out.as_mut_ptr() as *mut c_void),
            vystup as u32,
            Some(&mut n),
            None,
        )
    }
    .ok()?;
    out.truncate(n as usize);
    Some(out)
}

const PROTO_ATA: u32 = 2;
const PROTO_NVME: u32 = 3;
/// NVMeDataTypeIdentify i AtaDataTypeIdentify.
const TYP_IDENTITA: u32 = 1;
/// NVMeDataTypeLogPage i AtaDataTypeLogPage.
const TYP_LOG: u32 = 2;

/// StorageDeviceProtocolSpecificProperty: data přímo z protokolu disku.
fn protokol(h: &Otevreny, proto: u32, typ: u32, co: u32, podstrana: u32, delka: usize) -> Option<Vec<u8>> {
    let mut b = vec![0u8; 48 + delka];
    // STORAGE_PROPERTY_QUERY (8 B) + STORAGE_PROTOCOL_SPECIFIC_DATA (40 B).
    for (i, v) in [50, 0, proto, typ, co, podstrana, 40, delka as u32].into_iter().enumerate() {
        b[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    let out = ioctl(h, IOCTL_STORAGE_QUERY_PROPERTY, &b, 48 + delka)?;
    let posun = u32le(&out, 24)? as usize;
    let data = out.get(8usize.checked_add(posun)?..)?.get(..delka)?;
    data.iter().any(|&x| x != 0).then(|| data.to_vec())
}

fn u16le(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?))
}
fn u32le(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}
fn u64le(b: &[u8], i: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(i..i + 8)?.try_into().ok()?))
}

fn text(b: &[u8]) -> String {
    let konec = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    let s: String = b[..konec].iter().filter(|c| (0x20..0x7F).contains(*c)).map(|&c| c as char).collect();
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ── popis zařízení ───────────────────────────────────────────────

const BUS_NVME: u32 = 17;
const BUS_USB: u32 = 7;

fn sbernice(kod: u32) -> &'static str {
    match kod {
        1 => "SCSI",
        2 => "ATAPI",
        3 => "ATA",
        4 => "FireWire",
        6 => "Fibre Channel",
        BUS_USB => "USB",
        8 => "RAID",
        9 => "iSCSI",
        10 => "SAS",
        11 => "SATA",
        12 => "SD",
        13 => "MMC",
        14 | 15 => "virtuální",
        16 => "Prostory úložišť",
        BUS_NVME => "NVMe",
        _ => "",
    }
}

/// STORAGE_DEVICE_DESCRIPTOR: (sběrnice, výměnný, firmware, sériové číslo).
fn popis(h: &Otevreny) -> Option<(u32, bool, String, String)> {
    let b = ioctl(h, IOCTL_STORAGE_QUERY_PROPERTY, &[0u8; 12], 1024)?;
    let retezec = |kde: usize| -> String {
        u32le(&b, kde)
            .filter(|&o| o != 0)
            .and_then(|o| b.get(o as usize..))
            .map(text)
            .unwrap_or_default()
    };
    Some((u32le(&b, 28)?, *b.get(10)? != 0, retezec(20), retezec(24)))
}

fn velikost(h: &Otevreny) -> u64 {
    // DISK_GEOMETRY (24 B), za ní DiskSize.
    ioctl(h, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[], 256)
        .and_then(|b| u64le(&b, 24))
        .unwrap_or(0)
}

/// Počet operací od startu Windows — poznat, jestli je disk v klidu.
fn operaci(h: &Otevreny) -> Option<(u32, u32)> {
    let b = ioctl(h, IOCTL_DISK_PERFORMANCE, &[], 88)?;
    Some((u32le(&b, 40)?, u32le(&b, 44)?))
}

/// Má disk zrovna proud? Dotaz ho nebudí.
fn zapnuty(h: &Otevreny) -> bool {
    let mut on = BOOL(1);
    // SAFETY: výstup je lokální proměnná.
    let ok = unsafe { GetDevicePowerState(h.0, &mut on) };
    !ok.as_bool() || on.as_bool()
}

// ── oddíly ───────────────────────────────────────────────────────

fn druh_gpt(typ: &[u8]) -> &'static str {
    // První 4 bajty typu GUID stačí: tyhle se mezi sebou liší.
    match u32le(typ, 0).unwrap_or(0) {
        0xC12A_7328 => "EFI",
        0xE3C9_E316 => "vyhrazený",
        0xEBD0_A0A2 => "data",
        0xDE94_BBA4 => "obnovení",
        0x0FC6_3DAF => "Linux",
        0x0657_FD6D => "Linux swap",
        0xE75C_AF8F => "Prostory úložišť",
        0xAF9B_60A0 | 0x5808_C8AA => "dynamický",
        _ => "jiný",
    }
}

fn druh_mbr(typ: u8) -> &'static str {
    match typ {
        0x01 | 0x04 | 0x06 | 0x07 | 0x0B | 0x0C | 0x0E => "data",
        0x27 => "obnovení",
        0x42 => "dynamický",
        0x82 => "Linux swap",
        0x83 => "Linux",
        0xEF => "EFI",
        _ => "jiný",
    }
}

/// Rozbor DRIVE_LAYOUT_INFORMATION_EX: (GPT?, oddíly podle pořadí na disku).
fn rozbor_oddilu(b: &[u8]) -> Option<(Option<bool>, Vec<DiskOddil>)> {
    let gpt = match u32le(b, 0)? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    };
    let n = (u32le(b, 4)? as usize).min(128);
    let mut out = Vec::new();
    for i in 0..n {
        let Some(e) = b.get(48 + i * 144..48 + (i + 1) * 144) else { break };
        let (zacatek, delka) = (u64le(e, 8)?, u64le(e, 16)?);
        // Prázdná místa tabulky MBR a rozšířený oddíl (jen obal logických).
        if delka == 0 || (gpt == Some(false) && matches!(e[32], 0 | 0x05 | 0x0F)) {
            continue;
        }
        out.push(DiskOddil {
            zacatek,
            delka,
            druh: if gpt == Some(true) { druh_gpt(&e[32..48]) } else { druh_mbr(e[32]) }.into(),
            pismeno: None,
        });
    }
    out.sort_by_key(|o| o.zacatek);
    Some((gpt, out))
}

fn oddily(h: &Otevreny) -> (Option<bool>, Vec<DiskOddil>) {
    ioctl(h, IOCTL_DISK_GET_DRIVE_LAYOUT_EX, &[], 48 + 128 * 144)
        .and_then(|b| rozbor_oddilu(&b))
        .unwrap_or_default()
}

// ── NVMe ─────────────────────────────────────────────────────────

/// Identify Controller: co je to za disk a jaké má meze.
fn nvme_identita(r: &mut DiskHealthRow, b: &[u8]) {
    let vezmi = |cil: &mut String, s: String| {
        if !s.is_empty() {
            *cil = s;
        }
    };
    vezmi(&mut r.seriove, text(&b[4..24]));
    vezmi(&mut r.firmware, text(&b[64..72]));
    if let Some(v) = u32le(b, 80).filter(|&v| v != 0) {
        r.norma = format!("NVMe {}.{}", v >> 16, (v >> 8) & 0xFF);
    }
    let mez = |i| u16le(b, i).filter(|&k| k > 273).map(|k| k as i32 - 273);
    r.temp_mez = mez(266).or(mez(268));
    r.ssd = Some(true);
    r.funkce = vec!["SMART".into()];
    if u16le(b, 520).unwrap_or(0) & 0x04 != 0 {
        r.funkce.push("TRIM".into());
    }
    if b[525] & 1 != 0 {
        r.funkce.push("mezipaměť zápisu".into());
    }
}

/// Health log (LID 02h). false = prázdný, disk NVMe není.
fn nvme_log(r: &mut DiskHealthRow, l: &[u8]) -> bool {
    let Some(kelvin) = u16le(l, 1).filter(|&k| k != 0) else { return false };
    // Čítače jsou 128bitové; dolní polovina stačí na miliony let.
    let c = |i| u64le(l, i);
    r.temp_c = Some(kelvin as i32 - 273);
    r.critical = Some(l[0]);
    r.spare_pct = Some(l[3]);
    r.spare_mez = Some(l[4]);
    r.used_pct = Some(l[5]);
    // Jednotka přenosu je tisíc bloků po 512 B.
    r.precteno = c(32).map(|v| v.saturating_mul(512_000));
    r.zapsano = c(48).map(|v| v.saturating_mul(512_000));
    r.prikazu_cteni = c(64);
    r.prikazu_zapisu = c(80);
    r.zaneprazdnen_min = c(96);
    r.zapnuti = c(112);
    r.power_on_hours = c(128);
    r.nahla_vypnuti = c(144);
    r.chyby_dat = c(160);
    r.zaznamu_chyb = c(176);
    r.horko_min = Some(u32le(l, 192).unwrap_or(0) as u64 + u32le(l, 196).unwrap_or(0) as u64);
    r.cidla = (0..8)
        .filter_map(|i| u16le(l, 200 + i * 2))
        .filter(|&k| k > 0)
        .map(|k| k as i32 - 273)
        .collect();
    true
}

// ── ATA ──────────────────────────────────────────────────────────

/// Součet bajtů sektoru SMART musí být nula — jinak data nejsou SMART.
fn soucet_sedi(b: &[u8]) -> bool {
    b.len() == 512 && b.iter().any(|&x| x != 0) && b.iter().fold(0u8, |a, &x| a.wrapping_add(x)) == 0
}

/// Tabulka atributů; prázdná místa se přeskakují.
fn atributy(b: &[u8], prahy: &HashMap<u8, u8>) -> Option<Vec<SmartAtribut>> {
    if !soucet_sedi(b) {
        return None;
    }
    let v: Vec<_> = (0..30)
        .map(|i| &b[2 + i * 12..14 + i * 12])
        .filter(|a| a[0] != 0)
        .map(|a| {
            let mut raw = [0u8; 8];
            raw[..6].copy_from_slice(&a[5..11]);
            SmartAtribut {
                id: a[0],
                predpoved: a[1] & 1 != 0,
                hodnota: a[3],
                nejhorsi: a[4],
                prah: prahy.get(&a[0]).copied(),
                raw: u64::from_le_bytes(raw),
            }
        })
        .collect();
    (!v.is_empty()).then_some(v)
}

fn prahy_z(b: &[u8]) -> HashMap<u8, u8> {
    if !soucet_sedi(b) {
        return HashMap::new();
    }
    (0..30).map(|i| (b[2 + i * 12], b[3 + i * 12])).filter(|(id, _)| *id != 0).collect()
}

/// Text z IDENTIFY: znaky jsou po dvojicích prohozené.
fn ata_text(b: &[u8], slova: std::ops::Range<usize>) -> String {
    let v: Vec<u8> = slova.flat_map(|w| [b[w * 2 + 1], b[w * 2]]).collect();
    text(&v)
}

/// Je to opravdu odpověď na IDENTIFY DEVICE (a ne smetí z řadiče)?
fn je_identita(b: &[u8]) -> bool {
    let soucet_ok = b.len() == 512
        && (b[510] != 0xA5 || b.iter().fold(0u8, |a, &x| a.wrapping_add(x)) == 0);
    soucet_ok && b[1] & 0x80 == 0 && !ata_text(b, 27..47).is_empty()
}

fn ata_identita(r: &mut DiskHealthRow, b: &[u8]) {
    let w = |i: usize| u16le(b, i * 2).unwrap_or(0);
    r.model = ata_text(b, 27..47);
    r.seriove = ata_text(b, 10..20);
    r.firmware = ata_text(b, 23..27);
    match w(217) {
        1 => (r.ssd, r.otacky) = (Some(true), None),
        o @ 0x0401..=0xFFFE => (r.ssd, r.otacky) = (Some(false), Some(o)),
        _ => {}
    }
    let verze = w(80);
    if verze != 0 && verze != 0xFFFF {
        let v = 15 - verze.leading_zeros();
        r.norma = match v {
            0..=7 => format!("ATA-{v}"),
            8 => "ATA8-ACS".into(),
            _ => format!("ACS-{}", v - 7),
        };
    }
    let rychlost = |v: u16| match v {
        1 => "SATA 1,5 Gb/s",
        2 => "SATA 3 Gb/s",
        3 => "SATA 6 Gb/s",
        _ => "",
    };
    let sata = !matches!(w(76), 0 | 0xFFFF);
    if sata {
        r.rozhrani = rychlost(w(77) >> 1 & 7).into();
        r.rozhrani_max = rychlost((1..=3).rev().find(|i| w(76) >> i & 1 != 0).unwrap_or(0)).into();
    }
    r.funkce = [
        (w(85) & 1 != 0, "SMART"),
        (sata && w(76) & 0x100 != 0, "NCQ"),
        (w(169) & 1 != 0 && w(169) != 0xFFFF, "TRIM"),
        (w(86) & 0x08 != 0, "úsporný režim (APM)"),
        (w(85) & 0x20 != 0, "mezipaměť zápisu"),
    ]
    .into_iter()
    .filter(|(ma, _)| *ma)
    .map(|(_, s)| s.to_string())
    .collect();
}

/// Údaj z logu statistik: platí jen s příznaky „podporováno" a „platné".
fn statistika(b: &[u8], i: usize) -> Option<u64> {
    let v = u64le(b, i)?;
    (v >> 62 == 0b11).then_some(v & 0x00FF_FFFF_FFFF_FFFF)
}
/// Totéž pro teplotu: jeden bajt se znaménkem.
fn statistika_c(b: &[u8], i: usize) -> Option<i32> {
    statistika(b, i).map(|v| v as u8 as i8 as i32)
}

/// Statistiky jdou do záznamu vedle (`Pamet::stat`): čtou se zřídka a co
/// nedají, musí se v každém kole vzít čerstvé z atributů.
fn ata_statistiky(r: &mut DiskHealthRow, strana: u8, b: &[u8], sektor: u64) {
    // Bajt 2 je číslo strany: řadič, který vrací pořád totéž, se pozná.
    if b.get(2) != Some(&strana) {
        return;
    }
    match strana {
        1 => {
            r.zapnuti = statistika(b, 8);
            r.power_on_hours = statistika(b, 16);
            r.zapsano = statistika(b, 24).map(|s| s.saturating_mul(sektor));
            r.prikazu_zapisu = statistika(b, 32);
            r.precteno = statistika(b, 40).map(|s| s.saturating_mul(sektor));
            r.prikazu_cteni = statistika(b, 48);
        }
        5 => {
            r.temp_nejvyssi = statistika_c(b, 32);
            r.horko_min = statistika(b, 80);
            r.temp_mez = statistika_c(b, 88).filter(|c| *c > 30);
        }
        7 => r.used_pct = statistika(b, 8).map(|v| v.min(255) as u8),
        _ => {}
    }
}

/// Velikost logického sektoru z IDENTIFY; bez údaje 512 B.
fn ata_sektor_b(b: &[u8]) -> u64 {
    let w = |i: usize| u16le(b, i * 2).unwrap_or(0);
    if w(106) & 0xD000 != 0x5000 {
        return 512;
    }
    match (w(117) as u64 | (w(118) as u64) << 16) * 2 {
        v @ 512..=65536 => v,
        _ => 512,
    }
}

/// Čítače disku: ze statistik, a co ty nedaly, z atributů — jen tam, kde
/// je význam jistý.
fn ata_citace(r: &mut DiskHealthRow, stat: &DiskHealthRow, sektor: u64) {
    let a = |id: u8| r.atributy.iter().find(|a| a.id == id);
    // Horní bajty hodin a startů mívají výrobci pro sebe.
    let nizko = |id: u8| a(id).map(|x| x.raw & 0xFFFF_FFFF);
    r.temp_c = [194, 190]
        .into_iter()
        .find_map(|id| a(id).map(|x| (x.raw & 0xFF) as i32).filter(|c| (1..100).contains(c)));
    // Víc než 60 let provozu = disk čas počítá v jiných jednotkách.
    let hodiny = nizko(9).filter(|h| *h < 530_000);
    let zapnuti = nizko(12);
    let nahla = nizko(174).or(nizko(192)).filter(|_| r.ssd == Some(true));
    // Jednotky objemu a životnost se liší výrobce od výrobce.
    let m = r.model.to_uppercase();
    let znacka = |z: &[&str]| z.iter().any(|z| m.starts_with(z));
    let (objem, zivot): (Option<(u8, u8, u64)>, Option<u8>) = if znacka(&["SAMSUNG"]) {
        (Some((241, 242, sektor)), Some(177))
    } else if znacka(&["INTEL"]) {
        (Some((241, 242, 32 << 20)), Some(233))
    } else if znacka(&["KINGSTON"]) {
        (Some((241, 242, 1 << 30)), Some(231))
    } else if znacka(&["CT", "CRUCIAL", "MICRON"]) {
        (Some((246, 0, sektor)), Some(202))
    } else if znacka(&["ST"]) && r.ssd == Some(false) {
        (Some((241, 242, sektor)), None)
    } else {
        (None, None)
    };
    let zapsano = objem.and_then(|o| a(o.0).map(|x| x.raw.saturating_mul(o.2)));
    let precteno = objem.and_then(|o| a(o.1).map(|x| x.raw.saturating_mul(o.2)));
    let spotrebovano = zivot
        .filter(|_| r.ssd == Some(true))
        .and_then(|id| a(id).map(|x| 100u8.saturating_sub(x.hodnota)));
    r.power_on_hours = stat.power_on_hours.or(hodiny);
    r.zapnuti = stat.zapnuti.or(zapnuti);
    r.nahla_vypnuti = nahla;
    r.zapsano = stat.zapsano.or(zapsano);
    r.precteno = stat.precteno.or(precteno);
    r.used_pct = stat.used_pct.or(spotrebovano);
    r.prikazu_cteni = stat.prikazu_cteni;
    r.prikazu_zapisu = stat.prikazu_zapisu;
    r.temp_nejvyssi = stat.temp_nejvyssi;
    r.temp_mez = stat.temp_mez;
    r.horko_min = stat.horko_min;
}

// ── posouzení ────────────────────────────────────────────────────

/// Jména atributů, které mívají práh; stejná jako v tabulce (smart.js).
fn jmeno_atributu(id: u8) -> String {
    match id {
        1 => "chyby čtení",
        3 => "čas roztočení",
        5 => "vyměněné sektory",
        7 => "chyby vystavení",
        10 => "opakované roztočení",
        184 => "chyby přenosu uvnitř disku",
        187 => "neopravené chyby",
        196 => "pokusy o výměnu sektoru",
        197 => "podezřelé sektory",
        198 => "neopravitelné sektory",
        231 | 202 | 169 => "zbývající životnost",
        170 | 232 => "náhradní bloky",
        177 | 173 | 233 => "opotřebení paměti",
        _ => return format!("atribut {id:02X}"),
    }
    .into()
}

/// Celkový stav a jeho důvody. `selze` = disk sám hlásí blížící se konec.
fn posud(r: &mut DiskHealthRow, selze: bool) {
    let mut v: Vec<(u8, String)> = Vec::new();
    if selze {
        v.push((STAV_SPATNY, "disk sám hlásí, že brzy selže".into()));
    }
    if let Some(c) = r.critical {
        for (bit, stav, text) in [
            (0x01, STAV_SPATNY, "dochází náhradní bloky"),
            (0x02, STAV_POZOR, "teplota je mimo meze výrobce"),
            (0x04, STAV_SPATNY, "disk hlásí zhoršenou spolehlivost"),
            (0x08, STAV_SPATNY, "disk se přepnul jen ke čtení"),
            (0x10, STAV_POZOR, "selhala záloha mezipaměti disku"),
        ] {
            if c & bit != 0 {
                v.push((stav, text.into()));
            }
        }
    }
    match r.used_pct {
        Some(u) if u >= 100 => v.push((STAV_SPATNY, "životnost podle výrobce je vyčerpaná".into())),
        Some(u) if u >= 80 => v.push((STAV_POZOR, format!("zbývá {} % životnosti", 100 - u))),
        _ => {}
    }
    for a in &r.atributy {
        // Pod prahem: u předpovědních atributů výrobce čeká selhání.
        // Teplota (190, 194) pod prahem je jen horko.
        if a.prah.is_some_and(|p| p > 0 && a.hodnota <= p) {
            if matches!(a.id, 190 | 194) {
                v.push((STAV_POZOR, "disk se přehřívá".into()));
            } else {
                let stav = if a.predpoved { STAV_SPATNY } else { STAV_POZOR };
                v.push((stav, format!("pod mezí výrobce: {}", jmeno_atributu(a.id))));
            }
        }
        // Vadné sektory. U SSD jsou vyřazené bloky běžné opotřebení
        // a hodnotí je životnost.
        let n = a.raw & 0xFFFF_FFFF;
        if r.ssd != Some(true) && n > 0 {
            match a.id {
                5 => v.push((STAV_POZOR, format!("vyměněné vadné sektory: {n}"))),
                197 => v.push((STAV_POZOR, format!("sektory, které nejdou přečíst: {n}"))),
                198 => v.push((STAV_POZOR, format!("neopravitelné sektory: {n}"))),
                _ => {}
            }
        }
    }
    if let (Some(t), Some(m)) = (r.temp_c, r.temp_mez) {
        if t >= m && r.critical.unwrap_or(0) & 0x02 == 0 {
            v.push((STAV_POZOR, format!("{t} °C, výrobce dovoluje nejvýš {m} °C")));
        }
    }
    v.sort_by_key(|x| std::cmp::Reverse(x.0));
    r.stav = v.first().map_or(STAV_OK, |x| x.0);
    r.duvody = v.into_iter().map(|x| x.1).collect();
}

// ── PCIe linka ───────────────────────────────────────────────────

/// „PCIe 3.0 ×4": (teď, nejvíc), pro disk na sběrnici PCI Express.
fn pcie(index: u32) -> Option<(String, String)> {
    use windows::core::GUID;
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Get_DevNode_PropertyW, CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_List_SizeW,
        CM_Get_Device_Interface_PropertyW, CM_Get_Parent, CM_Locate_DevNodeW,
        CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_LOCATE_DEVNODE_NORMAL, CR_SUCCESS,
    };
    use windows::Win32::Devices::Properties::DEVPROPTYPE;
    use windows::Win32::Foundation::DEVPROPKEY;

    const DISK: GUID = GUID::from_u128(0x53f56307_b6bf_11d0_94f2_00a0c91efb8b);
    const INSTANCE: DEVPROPKEY =
        DEVPROPKEY { fmtid: GUID::from_u128(0x78c34fc8_104a_4aca_9ea4_524d52996e57), pid: 256 };
    let linka = |pid| DEVPROPKEY { fmtid: GUID::from_u128(0x3ab22e31_8264_4b4e_9af5_a8d2d8e33e62), pid };

    // SAFETY: dvoufázové čtení do vlastních bufferů, délky se předávají.
    unsafe {
        let mut n = 0u32;
        if CM_Get_Device_Interface_List_SizeW(&mut n, &DISK, PCWSTR::null(), CM_GET_DEVICE_INTERFACE_LIST_PRESENT)
            != CR_SUCCESS
        {
            return None;
        }
        let mut buf = vec![0u16; n as usize];
        if CM_Get_Device_Interface_ListW(&DISK, PCWSTR::null(), &mut buf, CM_GET_DEVICE_INTERFACE_LIST_PRESENT)
            != CR_SUCCESS
        {
            return None;
        }
        let cesta = buf.split(|&c| c == 0).filter(|s| !s.is_empty()).find(|s| {
            otevri_cestu(&String::from_utf16_lossy(s), 0)
                .and_then(|h| ioctl(&h, IOCTL_STORAGE_GET_DEVICE_NUMBER, &[], 12))
                .and_then(|b| u32le(&b, 4))
                == Some(index)
        })?;
        let cesta: Vec<u16> = cesta.iter().copied().chain([0]).collect();
        let mut typ = DEVPROPTYPE(0);
        let mut id = [0u16; 512];
        let mut delka = std::mem::size_of_val(&id) as u32;
        if CM_Get_Device_Interface_PropertyW(
            PCWSTR(cesta.as_ptr()),
            &INSTANCE,
            &mut typ,
            Some(id.as_mut_ptr() as *mut u8),
            &mut delka,
            0,
        ) != CR_SUCCESS
        {
            return None;
        }
        id[511] = 0;
        let mut uzel = 0u32;
        if CM_Locate_DevNodeW(&mut uzel, PCWSTR(id.as_ptr()), CM_LOCATE_DEVNODE_NORMAL) != CR_SUCCESS {
            return None;
        }
        let cislo = |uzel: u32, pid: u32| -> Option<u32> {
            let mut typ = DEVPROPTYPE(0);
            let mut v = [0u8; 4];
            let mut n = 4u32;
            (CM_Get_DevNode_PropertyW(uzel, &linka(pid), &mut typ, Some(v.as_mut_ptr()), &mut n, 0)
                == CR_SUCCESS
                && n == 4)
                .then(|| u32::from_le_bytes(v))
        };
        let popis = |r: u32, s: u32| {
            let gen = match r {
                1 => "1.0",
                2 => "2.0",
                3 => "3.0",
                4 => "4.0",
                5 => "5.0",
                6 => "6.0",
                _ => return String::new(),
            };
            format!("PCIe {gen} ×{s}")
        };
        // Disk → řadič NVMe; linku nese první předek na PCI.
        for _ in 0..3 {
            let mut otec = 0u32;
            if CM_Get_Parent(&mut otec, uzel, 0) != CR_SUCCESS {
                return None;
            }
            uzel = otec;
            if let (Some(r), Some(s)) = (cislo(uzel, 9), cislo(uzel, 10)) {
                let max = popis(cislo(uzel, 11).unwrap_or(0), cislo(uzel, 12).unwrap_or(0));
                return Some((popis(r, s), max));
            }
        }
        None
    }
}

// ── čtečka ───────────────────────────────────────────────────────

/// Co se o disku pamatuje mezi koly.
struct Pamet {
    row: DiskHealthRow,
    bus: u32,
    /// Sériové číslo podle Windows — pozná výměnu disku.
    klic: String,
    prahy: HashMap<u8, u8>,
    /// Naposledy přečtené statistiky disku ATA a které strany se čtou.
    stat: DiskHealthRow,
    strany: Vec<u8>,
    /// Strany, které už někdy odpověděly; ty se kvůli jedné chybě nevzdají.
    overene: Vec<u8>,
    sektor: u64,
    /// Operace na disku při posledním pokusu o měření.
    operaci: Option<(u32, u32)>,
    /// Operace na disku v minulém kole, ať se měřilo, nebo ne.
    minule: Option<(u32, u32)>,
    /// Velikost a oddíly je třeba (znovu) přečíst.
    oddily_stare: bool,
    statistiky: Option<Instant>,
    /// Neúspěšných pokusů po sobě, kdy byl poslední a jak dlouho teď čekat.
    neuspechu: u8,
    pokus: Option<Instant>,
    cekat: Option<Duration>,
    druha_sance: bool,
    /// Disk za řadičem RAID odpovídá jako NVMe.
    jako_nvme: bool,
    /// Disk SMART neumí předat; znovu až po přepojení.
    vzdano: bool,
}

/// Čte zdraví všech disků. Drží ji jedno vlákno služby: pomalý disk tak
/// nezdrží vzorkování ani odpovědi aplikaci.
#[derive(Default)]
pub struct Ctecka {
    disky: HashMap<u32, Pamet>,
}

impl Ctecka {
    /// Jedno kolo přes všechny připojené disky. Čerstvě změřené poznáš
    /// podle `zmereno_ts == Some(ted)`.
    pub fn kolo(&mut self, ted: i64) -> Vec<DiskHealthRow> {
        let svazky = crate::volumes::umisteni();
        let mut out = Vec::new();
        for index in 0..16 {
            let Some(h) = otevri(index) else {
                self.disky.remove(&index);
                continue;
            };
            // Popis, model i stav napájení drží Windows, disk nebudí.
            let (bus, vymenny, firmware, seriove) = popis(&h).unwrap_or_default();
            // Pod týmž číslem může být po přepojení jiný disk.
            if !self.disky.get(&index).is_some_and(|p| p.bus == bus && p.klic == seriove) {
                let row = DiskHealthRow {
                    index,
                    model: crate::disk::model(h.0, index),
                    seriove: seriove.clone(),
                    firmware,
                    vymenny,
                    sbernice: sbernice(bus).into(),
                    ..Default::default()
                };
                self.disky.insert(index, Pamet::nova(row, bus, seriove.clone()));
            }
            let Some(p) = self.disky.get_mut(&index) else { continue };
            p.row.spi = !zapnuty(&h);
            let operaci = operaci(&h);
            // Na disku, kde od minulého kola někdo pracoval, je „spí" omyl řadiče.
            let muze_spat = p.minule.is_none() || operaci == p.minule;
            // Velikost a oddíly se bez provozu na disku změnit nemohly.
            p.oddily_stare |= operaci != p.minule;
            p.minule = operaci;
            if !p.row.spi && p.oddily_stare {
                let v = velikost(&h);
                if p.row.velikost != 0 && v != p.row.velikost {
                    // Jiný disk ve stejném USB doku.
                    let row = DiskHealthRow {
                        index,
                        model: crate::disk::model(h.0, index),
                        vymenny,
                        sbernice: sbernice(bus).into(),
                        ..Default::default()
                    };
                    *p = Pamet::nova(row, bus, seriove);
                    p.minule = operaci;
                }
                p.oddily_stare = false;
                p.row.velikost = v;
                (p.row.gpt, p.row.oddily) = oddily(&h);
            }
            for o in &mut p.row.oddily {
                o.pismeno = svazky.iter().find(|s| s.1 == index && s.2 == o.zacatek).map(|s| s.0);
            }
            if !p.row.spi {
                p.mer(&h, operaci, muze_spat, ted);
            }
            out.push(p.row.clone());
        }
        out
    }
}

/// Výsledek jednoho pokusu.
#[derive(PartialEq)]
enum Pokus {
    Zmereno,
    Neodpovedel,
    /// Tenhle disk SMART nepředá nikdy; ptát se dál nemá smysl.
    Nejde(&'static str),
    Spi,
}

impl Pamet {
    fn nova(row: DiskHealthRow, bus: u32, klic: String) -> Self {
        Pamet {
            row,
            bus,
            klic,
            prahy: HashMap::new(),
            stat: DiskHealthRow::default(),
            strany: vec![1, 5, 7],
            overene: Vec::new(),
            sektor: 512,
            operaci: None,
            minule: None,
            oddily_stare: true,
            statistiky: None,
            neuspechu: 0,
            pokus: None,
            cekat: None,
            druha_sance: true,
            jako_nvme: false,
            vzdano: false,
        }
    }

    fn mer(&mut self, h: &Otevreny, operaci: Option<(u32, u32)>, muze_spat: bool, ted: i64) {
        if self.vzdano {
            return;
        }
        if self.pokus.zip(self.cekat).is_some_and(|(t, c)| t.elapsed() < c) {
            return;
        }
        // Točivý disk (nebo neznámý) v klidu nerušit, ani po neúspěchu.
        let v_klidu = operaci.is_some() && operaci == self.operaci;
        if self.pokus.is_some() && self.row.ssd != Some(true) && v_klidu {
            return;
        }
        self.pokus = Some(Instant::now());
        self.operaci = operaci;
        let vysledek = match self.bus {
            BUS_NVME => self.mer_nvme(h),
            BUS_USB => self.mer_usb(muze_spat),
            3 | 11 => self.mer_ata(h),
            // SAS, SCSI a RAID: jeden pokus. Dotaz na SMART tu u disků bez
            // něj znamená skutečné čtení z plotny, opakovat se nesmí.
            // Který způsob zabral, ten už zůstane.
            1 | 8 | 10 if self.jako_nvme => self.mer_nvme(h),
            1 | 8 | 10 if self.row.zmereno_ts.is_some() => self.mer_ata(h),
            1 | 8 | 10 => {
                if self.mer_nvme(h) == Pokus::Zmereno {
                    self.jako_nvme = true;
                    Pokus::Zmereno
                } else if self.mer_ata(h) == Pokus::Zmereno {
                    Pokus::Zmereno
                } else {
                    Pokus::Nejde("řadič SMART disku nepředává")
                }
            }
            _ => Pokus::Nejde("tenhle typ disku SMART nemá"),
        };
        match vysledek {
            Pokus::Zmereno => {
                self.neuspechu = 0;
                self.cekat = None;
                self.row.bez_smart.clear();
                self.row.zmereno_ts = Some(ted);
            }
            Pokus::Spi => self.row.spi = true,
            Pokus::Nejde(proc_ne) => {
                if self.bus == BUS_USB && !self.row.vymenny && self.druha_sance {
                    self.druha_sance = false;
                    self.cekat = Some(DRUHA_SANCE);
                } else {
                    self.vzdano = true;
                }
                self.selhal(proc_ne);
            }
            Pokus::Neodpovedel => {
                self.neuspechu = self.neuspechu.saturating_add(1);
                self.cekat = (self.neuspechu >= POKUSU).then_some(ZNOVU_PO);
                if self.row.zmereno_ts.is_none() {
                    self.selhal("disk SMART nehlásí");
                } else if self.neuspechu >= POKUSU {
                    self.selhal("disk přestal SMART hlásit");
                }
            }
        }
    }

    /// Bez odpovědi se nedá tvrdit „v pořádku"; dřívější varování ale platí.
    fn selhal(&mut self, duvod: &str) {
        self.row.bez_smart = duvod.into();
        if self.row.stav == STAV_OK {
            self.row.stav = STAV_NEZNAMY;
        }
    }

    fn cas_statistik(&mut self) -> bool {
        let ano = self.statistiky.is_none_or(|t| t.elapsed() >= STATISTIKY_PO);
        if ano {
            self.statistiky = Some(Instant::now());
        }
        ano
    }

    fn mer_nvme(&mut self, h: &Otevreny) -> Pokus {
        let Some(log) = protokol(h, PROTO_NVME, TYP_LOG, 2, 0, 512) else { return Pokus::Neodpovedel };
        let prvni = self.row.zmereno_ts.is_none();
        if !nvme_log(&mut self.row, &log) {
            return Pokus::Neodpovedel;
        }
        if prvni {
            if let Some(b) = protokol(h, PROTO_NVME, TYP_IDENTITA, 1, 0, 4096) {
                nvme_identita(&mut self.row, &b);
            }
        }
        // Linka se mění s úsporným režimem, tak občas znovu.
        if self.cas_statistik() {
            if let Some((ted, max)) = pcie(self.row.index) {
                (self.row.rozhrani, self.row.rozhrani_max) = (ted, max);
            }
        }
        posud(&mut self.row, false);
        Pokus::Zmereno
    }

    fn mer_ata(&mut self, h: &Otevreny) -> Pokus {
        // STORAGE_PREDICT_FAILURE: verdikt disku (4 B) + 512 B SMART.
        let Some(b) = ioctl(h, IOCTL_STORAGE_PREDICT_FAILURE, &[], 516).filter(|b| b.len() == 516) else {
            return Pokus::Neodpovedel;
        };
        let selze = u32le(&b, 0) != Some(0);
        if !soucet_sedi(&b[4..]) {
            // Hodnoty nejsou, ale varování, že disk selže, se nesmí ztratit.
            if selze {
                posud(&mut self.row, true);
            }
            return Pokus::Neodpovedel;
        }
        if self.row.zmereno_ts.is_none() {
            if let Some(i) = protokol(h, PROTO_ATA, TYP_IDENTITA, 0, 0, 512).filter(|i| je_identita(i)) {
                ata_identita(&mut self.row, &i);
                self.sektor = ata_sektor_b(&i);
            }
            if let Some(d) = otevri_pro_prikazy(self.row.index) {
                self.prahy = ata_sektor(d.0, Cteni::SmartPrahy).map(|p| prahy_z(&p)).unwrap_or_default();
            }
        }
        if self.cas_statistik() {
            // Od nuly: co se teď nepřečte, vezme se z atributů.
            self.stat = DiskHealthRow::default();
            for &s in &self.strany {
                if let Some(l) = protokol(h, PROTO_ATA, TYP_LOG, 4, s as u32, 512) {
                    ata_statistiky(&mut self.stat, s, &l, self.sektor);
                }
            }
        }
        self.prijmi_atributy(&b[4..], selze)
    }

    fn mer_usb(&mut self, muze_spat: bool) -> Pokus {
        if self.row.vymenny {
            return Pokus::Nejde("flash disky a čtečky SMART nemají");
        }
        const NEPREDAVA: Pokus = Pokus::Nejde("USB řadič disku SMART nepředává");
        let Some(d) = otevri_pro_prikazy(self.row.index) else { return Pokus::Neodpovedel };
        let t = Instant::now();
        let spi = sat_spi(d.0);
        if t.elapsed() >= ZASEKNUTI {
            // Řadič se na příkazu zasekl. Další už mu neposílat.
            return if self.row.zmereno_ts.is_none() { NEPREDAVA } else { Pokus::Neodpovedel };
        }
        if muze_spat && spi == Some(true) {
            return Pokus::Spi;
        }
        let prvni = self.row.zmereno_ts.is_none();
        if prvni {
            let Some(i) = sat_sektor(d.0, Cteni::Identita).filter(|i| je_identita(i)) else {
                return NEPREDAVA;
            };
            ata_identita(&mut self.row, &i);
            self.sektor = ata_sektor_b(&i);
        }
        let Some(b) = sat_sektor(d.0, Cteni::SmartData).filter(|b| soucet_sedi(b)) else {
            return if prvni { NEPREDAVA } else { Pokus::Neodpovedel };
        };
        if prvni {
            self.prahy = sat_sektor(d.0, Cteni::SmartPrahy).map(|p| prahy_z(&p)).unwrap_or_default();
        }
        if self.cas_statistik() {
            // Od nuly: co se teď nepřečte, vezme se z atributů.
            self.stat = DiskHealthRow::default();
            for s in self.strany.clone() {
                match sat_sektor(d.0, Cteni::Statistiky(s)) {
                    Some(l) => {
                        ata_statistiky(&mut self.stat, s, &l, self.sektor);
                        if !self.overene.contains(&s) {
                            self.overene.push(s);
                        }
                    }
                    None => {
                        self.strana_selhala(s);
                        break;
                    }
                }
            }
        }
        self.prijmi_atributy(&b, false)
    }

    /// Na stranu, která nikdy neodpověděla, se už neptat; bez první strany
    /// řadič log neumí vůbec.
    fn strana_selhala(&mut self, s: u8) {
        if !self.overene.contains(&s) {
            self.strany.retain(|x| *x != s && s != 1);
        }
    }

    fn prijmi_atributy(&mut self, b: &[u8], selze: bool) -> Pokus {
        let Some(a) = atributy(b, &self.prahy) else { return Pokus::Neodpovedel };
        self.row.atributy = a;
        ata_citace(&mut self.row, &self.stat, self.sektor);
        posud(&mut self.row, selze);
        Pokus::Zmereno
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sektor SMART z (id, příznaky, hodnota, nejhorší, raw) se součtem.
    fn sektor(a: &[(u8, u8, u8, u8, u64)]) -> Vec<u8> {
        let mut b = vec![0u8; 512];
        b[0] = 10;
        for (i, x) in a.iter().enumerate() {
            let e = &mut b[2 + i * 12..14 + i * 12];
            (e[0], e[1], e[3], e[4]) = (x.0, x.1, x.2, x.3);
            e[5..11].copy_from_slice(&x.4.to_le_bytes()[..6]);
        }
        let s = b.iter().fold(0u8, |a, &x| a.wrapping_add(x));
        b[511] = 0u8.wrapping_sub(s);
        b
    }

    fn hdd(a: &[(u8, u8, u8, u8, u64)], prahy: &[(u8, u8)]) -> DiskHealthRow {
        let mut r = DiskHealthRow { ssd: Some(false), model: "ST2000DM008".into(), ..Default::default() };
        r.atributy = atributy(&sektor(a), &prahy.iter().copied().collect()).unwrap();
        ata_citace(&mut r, &DiskHealthRow::default(), 512);
        posud(&mut r, false);
        r
    }

    #[test]
    fn zdravy_disk() {
        let r = hdd(
            &[
                (1, 0x0F, 79, 61, 0x0483_81F1),
                (5, 0x33, 100, 100, 0),
                // Horní bajty hodin má Seagate pro sebe.
                (9, 0x32, 77, 77, 0xBB01_0000_50B7),
                (12, 0x32, 98, 98, 0x0AFF),
                (194, 0x22, 33, 46, 0x0011_0000_0021),
                (241, 0, 100, 253, 1000),
            ],
            &[(1, 6), (5, 10), (9, 0)],
        );
        assert_eq!((r.stav, r.duvody.len()), (STAV_OK, 0));
        assert_eq!(r.temp_c, Some(33));
        assert_eq!(r.power_on_hours, Some(20663));
        assert_eq!(r.zapnuti, Some(2815));
        assert_eq!(r.zapsano, Some(512_000));
        // SSD údaj u plotnového disku nesmí vzniknout.
        assert_eq!(r.used_pct, None);
    }

    #[test]
    fn vadne_sektory_a_prah() {
        let r = hdd(&[(5, 0x33, 100, 100, 8), (197, 0x12, 100, 100, 2)], &[]);
        assert_eq!(r.stav, STAV_POZOR);
        assert_eq!(r.duvody.len(), 2);
        let r = hdd(&[(5, 0x33, 9, 9, 4000)], &[(5, 10)]);
        assert_eq!(r.stav, STAV_SPATNY);
        // Nejhorší důvod je první.
        assert!(r.duvody[0].contains("vyměněné sektory"));
        // Práh 0 znamená „nehodnotí se", ne „pod prahem".
        assert_eq!(hdd(&[(9, 0x32, 0, 0, 1)], &[(9, 0)]).stav, STAV_OK);
        // Horký disk není umírající disk.
        assert_eq!(hdd(&[(190, 0x23, 38, 38, 62)], &[(190, 40)]).stav, STAV_POZOR);
    }

    // Čítače z atributů se musí hýbat, i když disk statistiky nevede.
    #[test]
    fn citace_neztuhnou() {
        let mut p = Pamet::nova(DiskHealthRow { ssd: Some(true), model: "Samsung SSD".into(), ..Default::default() }, 11, String::new());
        assert!(p.prijmi_atributy(&sektor(&[(9, 0, 99, 99, 10), (177, 0, 21, 21, 1)]), false) == Pokus::Zmereno);
        assert_eq!((p.row.power_on_hours, p.row.used_pct, p.row.stav), (Some(10), Some(79), STAV_OK));
        p.prijmi_atributy(&sektor(&[(9, 0, 99, 99, 11), (177, 0, 19, 19, 1)]), false);
        assert_eq!((p.row.power_on_hours, p.row.used_pct, p.row.stav), (Some(11), Some(81), STAV_POZOR));
        // Statistiky mají přednost.
        p.stat.power_on_hours = Some(500);
        p.prijmi_atributy(&sektor(&[(9, 0, 99, 99, 12)]), false);
        assert_eq!(p.row.power_on_hours, Some(500));
    }

    #[test]
    fn strana_ktera_uz_odpovedela_se_nevzdava() {
        let mut p = Pamet::nova(DiskHealthRow::default(), 7, String::new());
        p.strana_selhala(7);
        assert_eq!(p.strany, [1, 5]);
        p.overene.push(1);
        p.strana_selhala(1);
        assert_eq!(p.strany, [1, 5]);
        p.overene.clear();
        p.strana_selhala(1);
        assert!(p.strany.is_empty());
    }

    // Disk, který přestal odpovídat, nesmí zůstat zelený.
    #[test]
    fn umlkly_disk_neni_v_poradku() {
        let mut p = Pamet::nova(DiskHealthRow { stav: STAV_OK, ..Default::default() }, 7, String::new());
        p.selhal("x");
        assert_eq!((p.row.stav, p.row.bez_smart.as_str()), (STAV_NEZNAMY, "x"));
        p.row.stav = STAV_SPATNY;
        p.selhal("x");
        assert_eq!(p.row.stav, STAV_SPATNY);
    }

    #[test]
    fn velikost_sektoru() {
        let mut b = vec![0u8; 512];
        assert_eq!(ata_sektor_b(&b), 512);
        // 4Kn: 2048 slov na logický sektor.
        b[212..214].copy_from_slice(&0x5000u16.to_le_bytes());
        b[234..236].copy_from_slice(&2048u16.to_le_bytes());
        assert_eq!(ata_sektor_b(&b), 4096);
    }

    #[test]
    fn verdikt_disku_prebije_vse() {
        let mut r = DiskHealthRow::default();
        posud(&mut r, true);
        assert_eq!(r.stav, STAV_SPATNY);
    }

    #[test]
    fn poskozena_data_se_odmitnou() {
        let mut b = sektor(&[(5, 0x33, 100, 100, 0)]);
        b[100] ^= 1;
        assert!(atributy(&b, &HashMap::new()).is_none());
        assert!(atributy(&[0; 512], &HashMap::new()).is_none());
        assert!(atributy(&[], &HashMap::new()).is_none());
        assert!(prahy_z(&b).is_empty());
        assert!(!je_identita(&[0; 512]));
    }

    #[test]
    fn nvme_log_a_varovani() {
        let mut l = vec![0u8; 512];
        l[1..3].copy_from_slice(&313u16.to_le_bytes());
        (l[3], l[4], l[5]) = (100, 10, 22);
        l[48..56].copy_from_slice(&2u64.to_le_bytes());
        l[128..136].copy_from_slice(&20679u64.to_le_bytes());
        l[200..202].copy_from_slice(&313u16.to_le_bytes());
        let mut r = DiskHealthRow::default();
        assert!(nvme_log(&mut r, &l));
        posud(&mut r, false);
        assert_eq!((r.temp_c, r.used_pct, r.stav), (Some(40), Some(22), STAV_OK));
        assert_eq!((r.zapsano, r.power_on_hours), (Some(1_024_000), Some(20679)));
        assert_eq!(r.cidla, vec![40]);
        (l[0], l[5]) = (0x02, 85);
        nvme_log(&mut r, &l);
        posud(&mut r, false);
        assert_eq!((r.stav, r.duvody.len()), (STAV_POZOR, 2));
        l[0] = 0x08;
        nvme_log(&mut r, &l);
        posud(&mut r, false);
        assert_eq!(r.stav, STAV_SPATNY);
        assert!(!nvme_log(&mut r, &[0; 512]));
    }

    #[test]
    fn statistiky_jen_platne() {
        let mut b = vec![0u8; 512];
        b[2] = 1;
        b[8..16].copy_from_slice(&(0xC000_0000_0000_0AFFu64).to_le_bytes());
        // Podporované, ale neplatné (chybí bit 62).
        b[16..24].copy_from_slice(&(0x8000_0000_0000_0001u64).to_le_bytes());
        let mut r = DiskHealthRow::default();
        ata_statistiky(&mut r, 1, &b, 512);
        assert_eq!((r.zapnuti, r.power_on_hours), (Some(2815), None));
        // Řadič vrátil jinou stranu, než se chtěla.
        let mut r = DiskHealthRow::default();
        ata_statistiky(&mut r, 7, &b, 512);
        assert_eq!(r.used_pct, None);
    }

    #[test]
    fn oddily_mbr_i_gpt() {
        let oddil = |gpt: bool, z: u64, d: u64, typ: u32| {
            let mut e = vec![0u8; 144];
            e[0..4].copy_from_slice(&(gpt as u32).to_le_bytes());
            e[8..16].copy_from_slice(&z.to_le_bytes());
            e[16..24].copy_from_slice(&d.to_le_bytes());
            e[32..36].copy_from_slice(&typ.to_le_bytes());
            e
        };
        let tab = |gpt: bool, e: &[Vec<u8>]| {
            let mut b = vec![0u8; 48];
            b[0..4].copy_from_slice(&(gpt as u32).to_le_bytes());
            b[4..8].copy_from_slice(&(e.len() as u32).to_le_bytes());
            b.extend(e.concat());
            b
        };
        let (gpt, o) =
            rozbor_oddilu(&tab(true, &[oddil(true, 500, 9, 0xEBD0_A0A2), oddil(true, 100, 5, 0xC12A_7328)])).unwrap();
        assert_eq!(gpt, Some(true));
        assert_eq!(o.iter().map(|x| x.druh.as_str()).collect::<Vec<_>>(), ["EFI", "data"]);
        // MBR má čtyři místa, i když je obsazené jedno.
        let (gpt, o) =
            rozbor_oddilu(&tab(false, &[oddil(false, 1, 9, 0x0C), oddil(false, 0, 0, 0), oddil(false, 9, 9, 5)])).unwrap();
        assert_eq!((gpt, o.len()), (Some(false), 1));
        // Useknutá odpověď nesmí spadnout.
        assert!(rozbor_oddilu(&tab(true, &[oddil(true, 1, 1, 1)])[..100]).unwrap().1.is_empty());
    }

    // Na skutečných discích: čtečka nesmí spadnout a druhé kolo dává totéž.
    #[test]
    fn cte_disky_tohohle_pocitace() {
        let mut c = Ctecka::default();
        let a = c.kolo(1);
        let b = c.kolo(2);
        assert_eq!(a.len(), b.len());
        for r in &a {
            assert!(!r.model.is_empty());
            assert!(r.zmereno_ts.is_some() || !r.bez_smart.is_empty() || r.spi, "disk {}", r.index);
        }
    }
}
