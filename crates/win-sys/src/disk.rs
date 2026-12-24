//! Fyzické disky: kumulativní čítače čtení/zápisu (IOCTL_DISK_PERFORMANCE)
//! a model disku (IOCTL_STORAGE_QUERY_PROPERTY). Čítače se čtou 1×/s —
//! levné. U pevných disků se drží otevřený handle; u těch, které jde
//! za běhu vytáhnout (USB, karty), se otevírá na každé čtení, protože
//! držený handle by Windows bránil disk bezpečně odebrat.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;

use crate::Error;

// IOCTL kódy (winioctl.h).
const IOCTL_DISK_PERFORMANCE: u32 = 0x0007_0020;
const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002d_1400;

/// DISK_PERFORMANCE (výřez — čteme jen bajty, layout je stabilní).
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct DiskPerformance {
    bytes_read: i64,
    bytes_written: i64,
    read_time: i64,
    write_time: i64,
    idle_time: i64,
    read_count: u32,
    write_count: u32,
    queue_depth: u32,
    split_count: u32,
    query_time: i64,
    storage_device_number: u32,
    storage_manager_name: [u16; 8],
}

/// STORAGE_PROPERTY_QUERY (StorageDeviceProperty / PropertyStandardQuery).
#[repr(C)]
struct StoragePropertyQuery {
    property_id: u32,
    query_type: u32,
    additional: [u8; 1],
}

/// Handle zařízení, který se sám zavře.
struct Otevreny(HANDLE);

impl Drop for Otevreny {
    fn drop(&mut self) {
        // SAFETY: handle jsme otevřeli my.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Jeden fyzický disk.
pub struct Disk {
    pub index: u32,
    pub model: String,
    /// `None` = disk jde za běhu odebrat, otevírá se na každé čtení.
    handle: Option<Otevreny>,
}

// SAFETY: handle disku se používá výhradně z jednoho sampler vlákna.
unsafe impl Send for Disk {}

/// Kumulativní čítače disku. Časy jsou ve 100ns jednotkách — latence
/// na operaci = Δ(time) / Δ(count); queue_depth je okamžitá hloubka
/// fronty (pro klasifikaci záseku, SPEC kap. 3.3).
#[derive(Debug, Clone, Copy, Default)]
pub struct DiskCounters {
    pub read_bytes: u64,
    pub write_bytes: u64,
    pub read_time_100ns: u64,
    pub write_time_100ns: u64,
    pub read_count: u32,
    pub write_count: u32,
    pub queue_depth: u32,
}

/// Kolik fyzických disků se zkouší (PhysicalDrive0–15).
pub const MAX_DISKU: u32 = 16;

fn otevri(index: u32) -> Result<Otevreny, Error> {
    let path: Vec<u16> = std::ffi::OsString::from(format!(r"\\.\PhysicalDrive{index}"))
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: standardní otevření zařízení; přístup 0 (jen IOCTL).
    unsafe {
        CreateFileW(
            PCWSTR(path.as_ptr()),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    }
    .map(Otevreny)
    .map_err(|e| Error::Win32 {
        call: "CreateFileW(PhysicalDrive)",
        code: e.code().0,
    })
}

/// Otevře jeden fyzický disk; None = takový teď není.
pub fn open_disk(index: u32) -> Option<Disk> {
    let handle = otevri(index).ok()?;
    let model = model(handle.0, index);
    let odebiratelny = sbernice(handle.0).is_none_or(jde_odebrat);
    Some(Disk {
        index,
        model,
        handle: (!odebiratelny).then_some(handle),
    })
}

/// Otevře všechny dostupné fyzické disky.
pub fn open_disks() -> Vec<Disk> {
    (0..MAX_DISKU).filter_map(open_disk).collect()
}

/// Dá se disk na téhle sběrnici (STORAGE_BUS_TYPE) vytáhnout za běhu?
fn jde_odebrat(sbernice: u32) -> bool {
    // 1394, USB, SD, MMC.
    matches!(sbernice, 4 | 7 | 12 | 13)
}

/// Přečte kumulativní čítače disku.
pub fn counters(disk: &Disk) -> Result<DiskCounters, Error> {
    let docasny;
    let handle = match &disk.handle {
        Some(h) => h.0,
        None => {
            docasny = otevri(disk.index)?;
            docasny.0
        }
    };
    let mut perf = DiskPerformance::default();
    let mut returned = 0u32;
    // SAFETY: výstupní struktura žije po dobu volání; velikost sedí.
    unsafe {
        DeviceIoControl(
            handle,
            IOCTL_DISK_PERFORMANCE,
            None,
            0,
            Some(&mut perf as *mut _ as *mut c_void),
            std::mem::size_of::<DiskPerformance>() as u32,
            Some(&mut returned),
            None,
        )
    }
    .map_err(|e| Error::Win32 {
        call: "DeviceIoControl(IOCTL_DISK_PERFORMANCE)",
        code: e.code().0,
    })?;
    Ok(DiskCounters {
        read_bytes: perf.bytes_read.max(0) as u64,
        write_bytes: perf.bytes_written.max(0) as u64,
        read_time_100ns: perf.read_time.max(0) as u64,
        write_time_100ns: perf.write_time.max(0) as u64,
        read_count: perf.read_count,
        write_count: perf.write_count,
        queue_depth: perf.queue_depth,
    })
}

/// Model disku: Vendor+Product ze StorageDeviceProperty; NVMe disky
/// tam často nic nedají → fallback na registry
/// `SYSTEM\CurrentControlSet\Services\disk\Enum` (Prod_… segment).
pub(crate) fn model(handle: HANDLE, index: u32) -> String {
    query_model(handle, index).unwrap_or_else(|| format!("Disk {index}"))
}

fn query_model(handle: HANDLE, index: u32) -> Option<String> {
    let from_ioctl = query_model_ioctl(handle);
    if from_ioctl.is_some() {
        return from_ioctl;
    }
    query_model_registry(index)
}

/// STORAGE_DEVICE_DESCRIPTOR disku; řetězce leží za ním na offsetech.
fn deskriptor(handle: HANDLE) -> Option<[u8; 1024]> {
    let query = StoragePropertyQuery {
        property_id: 0, // StorageDeviceProperty
        query_type: 0,  // PropertyStandardQuery
        additional: [0],
    };
    let mut buf = [0u8; 1024];
    let mut returned = 0u32;
    // SAFETY: vstup i výstup jsou lokální buffery správných velikostí.
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(&query as *const _ as *const c_void),
            std::mem::size_of::<StoragePropertyQuery>() as u32,
            Some(buf.as_mut_ptr() as *mut c_void),
            buf.len() as u32,
            Some(&mut returned),
            None,
        )
    };
    ok.is_ok().then_some(buf)
}

/// Typ sběrnice (BusType na bajtu 28 deskriptoru). None = nezjištěno.
fn sbernice(handle: HANDLE) -> Option<u32> {
    let buf = deskriptor(handle)?;
    Some(u32::from_le_bytes([buf[28], buf[29], buf[30], buf[31]]))
}

fn query_model_ioctl(handle: HANDLE) -> Option<String> {
    let buf = deskriptor(handle)?;
    // STORAGE_DEVICE_DESCRIPTOR — skutečné rozložení:
    //   0  Version, 4 Size,
    //   8  DeviceType, 9 DeviceTypeModifier,
    //   10 RemovableMedia, 11 CommandQueueing,   ← čtyři BAJTY, ne offset
    //   12 VendorIdOffset, 16 ProductIdOffset, 20 ProductRevisionOffset,
    //   24 SerialNumberOffset, 28 BusType.
    //
    // Čtlo se od 8 a od 12, tedy o čtyři bajty vedle: jako „vendor" se
    // bral shluk příznaků a jako „produkt" vendor. Model disku pak
    // v záznamu chyběl nebo z něj zbyla jen značka.
    let read_str = |off_pos: usize| -> String {
        let Ok(bytes) = buf[off_pos..off_pos + 4].try_into() else {
            return String::new();
        };
        let off = u32::from_le_bytes(bytes) as usize;
        if off == 0 || off >= buf.len() {
            return String::new();
        }
        let end = buf[off..]
            .iter()
            .position(|&b| b == 0)
            .map(|p| p + off)
            .unwrap_or(buf.len());
        String::from_utf8_lossy(&buf[off..end]).trim().to_string()
    };
    let vendor = read_str(12);
    let product = read_str(16);
    // Řada disků má vendor prázdný a celý název v produktu; jiné ho mají
    // na začátku produktu ještě jednou („Samsung" + „Samsung SSD 990").
    let s = if product.to_lowercase().starts_with(&vendor.to_lowercase()) {
        product
    } else {
        format!("{vendor} {product}")
    };
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    (!s.is_empty()).then_some(s)
}

/// Fallback: friendly název z `Services\disk\Enum\{index}` — hodnota
/// obsahuje device instance id se segmentem `Prod_<model>`.
fn query_model_registry(index: u32) -> Option<String> {
    use windows::core::HSTRING;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};

    let subkey = HSTRING::from(r"SYSTEM\CurrentControlSet\Services\disk\Enum");
    let value = HSTRING::from(index.to_string());
    let mut len = 0u32;
    // SAFETY: dvoufázové čtení dle kontraktu RegGetValueW.
    unsafe {
        if RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &subkey,
            &value,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut len),
        )
        .is_err()
        {
            return None;
        }
        let mut buf = vec![0u16; (len as usize).div_ceil(2)];
        if RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &subkey,
            &value,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut len),
        )
        .is_err()
        {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let id = String::from_utf16_lossy(&buf[..end]);
        // Např. "SCSI\Disk&Ven_NVMe&Prod_Samsung SSD 970\4&..."
        let model = id
            .split("Prod_")
            .nth(1)
            .map(|rest| rest.split('\\').next().unwrap_or(rest))
            .map(|s| s.replace('_', " ").trim().to_string())
            .filter(|s| !s.is_empty());
        model
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Držený handle by u USB disku bránil bezpečnému odebrání.
    #[test]
    fn odebiratelne_jen_vnejsi_sbernice() {
        for usb_1394_sd_mmc in [7, 4, 12, 13] {
            assert!(jde_odebrat(usb_1394_sd_mmc));
        }
        // ATA, RAID, SAS, SATA, NVMe.
        for vnitrni in [3, 8, 10, 11, 17] {
            assert!(!jde_odebrat(vnitrni));
        }
    }

    // Na jakémkoli stroji: co jde otevřít, to má index v mezích, a disk
    // čtený přes dočasný handle dá totéž co přes držený.
    #[test]
    fn citace_i_bez_drzeneho_handlu() {
        for mut d in open_disks() {
            assert!(d.index < MAX_DISKU);
            let drzeny = counters(&d);
            d.handle = None;
            assert_eq!(drzeny.is_ok(), counters(&d).is_ok(), "disk {}", d.index);
        }
        assert!(open_disk(4_000_000).is_none());
    }
}
