//! ETW (SPEC kap. 3.2): realtime session pro události procesů a černá
//! skříňka ve file módu (.etl, rotující ring).
//!
//! POZOR na rozsah záruky. Skříňka NENÍ registrovaná jako autologger
//! v registru — zakládá ji `StartTraceW` až po startu služby, takže
//! restart stroje nepřežije a po BSODu v ní chybí to, co v okamžiku
//! bugchecku leželo v bufferech (nejvýš `FlushTimer`, tedy 5 s).
//! Řádné zastavení služby buffery dopíše, protože `Drop` volá
//! `ControlTraceW(STOP)`. Kdyby měla skříňka pád opravdu přežít celá,
//! musel by ji zakládat autologger v
//! `HKLM\SYSTEM\CurrentControlSet\Control\WMI\Autologger` — to zatím
//! neděláme a SPEC 16.3 v tomhle bodě popisuje cíl, ne stav.
//!
//! Realtime konzumujeme jen Microsoft-Windows-Kernel-Process
//! (ProcessStart/Stop s exit kódem a pravým parent PID — to žádné
//! jiné API nedá). Hard faulty a latence disku jdou levněji z PDH a
//! IOCTL (Kernel-Memory na Win10 hard-fault keyword nemá — ověřeno
//! `logman query providers`). Černá skříňka nahrává navíc Kernel-Disk
//! pro forenzní analýzu okna pádu.
//!
//! Sessions vyžadují admin/SYSTEM — služba běží jako SYSTEM, konzole
//! elevovaně. Kolize jmen (session přežila pád procesu) se řeší
//! stop + retry.

use std::ffi::c_void;
use std::sync::mpsc::{Receiver, Sender};

use windows::core::{GUID, PWSTR};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_SUCCESS};
use windows::Win32::System::Diagnostics::Etw::{
    CloseTrace, ControlTraceW, EnableTraceEx2, OpenTraceW, ProcessTrace, StartTraceW,
    CONTROLTRACE_HANDLE, EVENT_CONTROL_CODE_ENABLE_PROVIDER, EVENT_RECORD,
    EVENT_TRACE_CONTROL_FLUSH, EVENT_TRACE_CONTROL_STOP, EVENT_TRACE_FILE_MODE_CIRCULAR,
    EVENT_TRACE_LOGFILEW,
    EVENT_TRACE_PROPERTIES, EVENT_TRACE_REAL_TIME_MODE, PROCESS_TRACE_MODE_EVENT_RECORD,
    PROCESS_TRACE_MODE_REAL_TIME, WNODE_FLAG_TRACED_GUID,
};

use crate::Error;

/// Microsoft-Windows-Kernel-Process.
const KERNEL_PROCESS: GUID = GUID::from_u128(0x22FB2CD6_0E7B_422B_A0C7_2FAD1FD0E716);
/// Microsoft-Windows-Kernel-Disk.
const KERNEL_DISK: GUID = GUID::from_u128(0xC7BDE69A_E1E0_4177_B6EF_283AD1525271);
/// Microsoft-Windows-Kernel-Network (SPEC kap. 12.1 — trafik per PID).
const KERNEL_NETWORK: GUID = GUID::from_u128(0x7DD42A49_5329_4832_8DFD_43D979153A88);
/// WINEVENT_KEYWORD_PROCESS.
const KW_PROCESS: u64 = 0x10;
/// KERNEL_NETWORK_KEYWORD_IPV4 | IPV6 — datové události obou rodin.
const KW_NET: u64 = 0x30;
/// TRACE_LEVEL_INFORMATION.
const LEVEL_INFO: u8 = 4;

/// Událost procesu z ETW.
#[derive(Debug, Clone)]
pub enum ProcEvent {
    /// Nový proces: (ts unix, pid, parent pid).
    Start { ts: i64, pid: u32, parent: u32 },
    /// Konec procesu: (ts unix, pid, exit code).
    Stop { ts: i64, pid: u32, exit_code: u32 },
}

/// Běžící ETW session (controller handle). Drop session zastaví.
pub struct Session {
    handle: CONTROLTRACE_HANDLE,
    name: Vec<u16>,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = stop_session_by_name(&mut self.name.clone(), Some(self.handle));
    }
}

/// Vlastnosti session se jménem (a případně souborem) v jednom bufferu,
/// jak to EVENT_TRACE_PROPERTIES vyžaduje.
fn build_props(file: Option<&str>) -> (Vec<u8>, usize, usize) {
    const MAX_CHARS: usize = 512;
    let head = std::mem::size_of::<EVENT_TRACE_PROPERTIES>();
    let name_off = head;
    let file_off = head + MAX_CHARS * 2;
    let total = head + MAX_CHARS * 4;
    let mut buf = vec![0u8; total];

    // SAFETY: buffer je čerstvě alokovaný, dost velký na strukturu.
    let props = unsafe { &mut *(buf.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES) };
    props.Wnode.BufferSize = total as u32;
    props.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
    props.Wnode.ClientContext = 1; // QPC
    props.LoggerNameOffset = name_off as u32;
    match file {
        Some(path) => {
            props.LogFileMode = EVENT_TRACE_FILE_MODE_CIRCULAR;
            props.MaximumFileSize = 64; // MB — rotující ring (SPEC 16.3)
            // Cena flushe se snižuje VELIKOSTÍ bufferu, ne jeho odkladem.
            //
            // ETW při vypršení časovače zapíše na disk rozepsaný buffer
            // za KAŽDÉ jádro. Se 64 kB a sekundovým časovačem to na
            // dvanáctijádrovém stroji dělá skoro 800 kB/s trvale —
            // odtud naměřených ~550 kB/s zápisu služby, a protože
            // skříňka sbírá i diskové události, částečně se tím krmila
            // sama.
            //
            // Odklad na 60 s to spravil, ale zaplatil tím to jediné,
            // kvůli čemu skříňka existuje: v archivu chyběla celá
            // poslední minuta před pádem, tedy přesně okno incidentu.
            // Osmikilobajtový buffer stojí osmkrát míň, takže se
            // pětisekundový časovač vejde do ~10 kB/s a v souboru
            // chybí nejvýš pět sekund.
            props.BufferSize = 8; // kB na buffer
            props.FlushTimer = 5; // s
            props.LogFileNameOffset = file_off as u32;
            let wide: Vec<u16> = path.encode_utf16().take(MAX_CHARS - 1).collect();
            let dst = &mut buf[file_off..file_off + wide.len() * 2];
            // SAFETY: kopie u16 → bajty do rezervovaného úseku bufferu.
            dst.copy_from_slice(unsafe {
                std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2)
            });
        }
        None => {
            props.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
            // Realtime doručení bez čekání na plný buffer — tady je
            // sekunda na místě, nic se přitom nezapisuje na disk.
            props.BufferSize = 64; // kB na buffer
            props.FlushTimer = 1;
            props.LogFileNameOffset = 0;
        }
    }
    (buf, name_off, file_off)
}

/// Vynutí zápis rozepsaných bufferů session do souboru.
///
/// Používá se před archivací okna incidentu, aby v souboru bylo
/// i posledních pár sekund. Když session neexistuje (typicky proto,
/// že se archivuje hned po startu služby, tedy dřív, než se skříňka
/// vůbec založí), vrátí `ERROR_WMI_INSTANCE_NOT_FOUND` — to není
/// chyba, jen se nemá co zapisovat.
pub fn flush_session(name: &str) -> Result<(), Error> {
    let (mut buf, name_off, _) = build_props(None);
    let mut wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let dst = &mut buf[name_off..name_off + wide.len() * 2];
    // SAFETY: kopie u16 → bajty do rezervovaného úseku bufferu.
    dst.copy_from_slice(unsafe {
        std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2)
    });
    // SAFETY: props buffer má správnou velikost; jméno je nul-ukončené.
    let rc = unsafe {
        ControlTraceW(
            CONTROLTRACE_HANDLE::default(),
            PWSTR(wide.as_mut_ptr()),
            buf.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES,
            EVENT_TRACE_CONTROL_FLUSH,
        )
    };
    if rc == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(Error::Win32 {
            call: "ControlTraceW(flush)",
            code: rc.0 as i32,
        })
    }
}

/// Zastaví session daného jména (úklid po pádu / před restartem).
fn stop_session_by_name(
    name: &mut [u16],
    handle: Option<CONTROLTRACE_HANDLE>,
) -> Result<(), Error> {
    let (mut buf, _, _) = build_props(None);
    // SAFETY: props buffer má správnou velikost; jméno je nul-ukončené.
    let rc = unsafe {
        ControlTraceW(
            handle.unwrap_or_default(),
            PWSTR(name.as_mut_ptr()),
            buf.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES,
            EVENT_TRACE_CONTROL_STOP,
        )
    };
    if rc == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(Error::Win32 {
            call: "ControlTraceW(stop)",
            code: rc.0 as i32,
        })
    }
}

/// Spustí session (realtime když `file` je None, jinak circular file)
/// a zapne na ní dané providery (guid, matchanykeyword).
pub fn start_session(
    name: &str,
    file: Option<&str>,
    providers: &[(GUID, u64)],
) -> Result<Session, Error> {
    let mut wname: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let (mut buf, _, _) = build_props(file);

    // SAFETY: props buffer drží jméno i soubor uvnitř; při kolizi
    // starou session zastavíme a zkusíme znovu.
    let mut handle = CONTROLTRACE_HANDLE::default();
    unsafe {
        let mut rc = StartTraceW(
            &mut handle,
            PWSTR(wname.as_mut_ptr()),
            buf.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES,
        );
        if rc == ERROR_ALREADY_EXISTS {
            let _ = stop_session_by_name(&mut wname, None);
            let (mut buf2, _, _) = build_props(file);
            buf = buf2.clone();
            rc = StartTraceW(
                &mut handle,
                PWSTR(wname.as_mut_ptr()),
                buf2.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES,
            );
        }
        if rc != ERROR_SUCCESS {
            return Err(Error::Win32 {
                call: "StartTraceW",
                code: rc.0 as i32,
            });
        }
        for (guid, keywords) in providers {
            let rc = EnableTraceEx2(
                handle,
                guid,
                EVENT_CONTROL_CODE_ENABLE_PROVIDER.0,
                LEVEL_INFO,
                *keywords,
                0,
                0,
                None,
            );
            if rc != ERROR_SUCCESS {
                let _ = stop_session_by_name(&mut wname, Some(handle));
                return Err(Error::Win32 {
                    call: "EnableTraceEx2",
                    code: rc.0 as i32,
                });
            }
        }
    }
    let _ = buf; // props musí žít přes StartTraceW, dál ne
    Ok(Session {
        handle,
        name: wname,
    })
}

/// Realtime session pro daemon: Kernel-Process (start/stop procesů)
/// a Kernel-Network (objem trafiku per PID, SPEC 12.1). Síťové
/// události se neukládají po jedné — agregují se hned v callbacku
/// (SPEC 15.3, pravidlo nákladu platí i tady).
pub fn start_realtime(name: &str) -> Result<Session, Error> {
    start_session(
        name,
        None,
        &[(KERNEL_PROCESS, KW_PROCESS), (KERNEL_NETWORK, KW_NET)],
    )
}

/// Černá skříňka: circular .etl, Kernel-Process + Kernel-Disk.
pub fn start_blackbox(name: &str, etl_path: &str) -> Result<Session, Error> {
    start_session(
        name,
        Some(etl_path),
        &[(KERNEL_PROCESS, KW_PROCESS), (KERNEL_DISK, 0)],
    )
}

/// Součty bajtů per PID: (přijato, odesláno).
pub type NetTotalsByPid = std::collections::HashMap<u32, (u64, u64)>;

/// Kam proces mluví: PID, protějšek a jeho port (0 = efemerní, tedy
/// náhodný port klienta, který nic neříká a jen by štěpil součty).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NetKey {
    pub pid: u32,
    pub remote: std::net::IpAddr,
    pub port: u16,
}

/// Součty bajtů per protějšek: (přijato, odesláno). Bere se přes
/// `Consumer::take_net()` — mapa se vymění za prázdnou, takže drží
/// vždy jen data od posledního odběru a nemá jak růst donekonečna.
pub type NetTotals = std::collections::HashMap<NetKey, (u64, u64)>;

/// Od tohohle portu výš jsou porty náhodně přidělené (výchozí rozsah
/// Windows i IANA).
const EFEMERNI_OD: u16 = 49152;

/// Protějšek z payloadu Kernel-Network: PID u32, size u32, daddr, saddr
/// (4 nebo 16 bajtů v síťovém pořadí), dport u16, sport u16.
///
/// `daddr` je u TCP vždycky protější strana, u přijatého UDP na to ale
/// spoléhat nejde. Když je `daddr` adresa téhle sítě a `saddr` veřejná,
/// protějšek je ta veřejná.
fn protejsek(data: &[u8], v6: bool) -> Option<(std::net::IpAddr, u16)> {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    let n = if v6 { 16 } else { 4 };
    if data.len() < 8 + 2 * n + 4 {
        return None;
    }
    let adresa = |od: usize| -> IpAddr {
        if v6 {
            let b: [u8; 16] = data[od..od + 16].try_into().unwrap();
            // ::ffff:a.b.c.d je IPv4 — jinak by tentýž server měl dva řádky.
            let a = Ipv6Addr::from(b);
            a.to_ipv4_mapped().map_or(IpAddr::V6(a), IpAddr::V4)
        } else {
            let b: [u8; 4] = data[od..od + 4].try_into().unwrap();
            IpAddr::V4(Ipv4Addr::from(b))
        }
    };
    let port = |od: usize| u16::from_be_bytes([data[od], data[od + 1]]);
    let (d, s) = (adresa(8), adresa(8 + n));
    let (dp, sp) = (port(8 + 2 * n), port(8 + 2 * n + 2));
    let (a, p) = if !verejna(d) && verejna(s) { (s, sp) } else { (d, dp) };
    Some((a, if p >= EFEMERNI_OD { 0 } else { p }))
}

/// Adresa na internetu (ne tenhle počítač, místní síť ani multicast).
fn verejna(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(a) => {
            !(a.is_private()
                || a.is_loopback()
                || a.is_link_local()
                || a.is_unspecified()
                || a.is_multicast()
                || a.is_broadcast())
        }
        std::net::IpAddr::V6(a) => {
            let s = a.segments()[0];
            !(a.is_loopback()
                || a.is_unspecified()
                || a.is_multicast()
                || (0xfe80..=0xfebf).contains(&s)
                || (0xfc00..=0xfdff).contains(&s))
        }
    }
}

/// Kontext konzumenta předávaný do C callbacku.
struct ConsumerCtx {
    tx: Sender<ProcEvent>,
    net: std::sync::Mutex<NetTotals>,
}

/// SAFETY: volá ETW runtime; record je platný po dobu callbacku.
unsafe extern "system" fn on_event(record: *mut EVENT_RECORD) {
    let Some(record) = record.as_ref() else {
        return;
    };
    let ctx = record.UserContext as *const ConsumerCtx;
    let Some(ctx) = ctx.as_ref() else { return };
    if record.EventHeader.ProviderId == KERNEL_NETWORK {
        // Datové události TCP/UDP v4/v6: payload začíná PID (u32)
        // a size (u32), za nimi adresy a porty (kam a kolik, ne co).
        // ID dle manifestu: 10/26 TCP send, 11/27 TCP recv,
        // 42/58 UDP send, 43/59 UDP recv.
        let id = record.EventHeader.EventDescriptor.Id;
        let sent = matches!(id, 10 | 26 | 42 | 58);
        let recv = matches!(id, 11 | 27 | 43 | 59);
        if !sent && !recv {
            return;
        }
        let data = std::slice::from_raw_parts(
            record.UserData as *const u8,
            record.UserDataLength as usize,
        );
        if data.len() < 8 {
            return;
        }
        let pid = u32::from_le_bytes(data[0..4].try_into().unwrap());
        let size = u32::from_le_bytes(data[4..8].try_into().unwrap()) as u64;
        let v6 = matches!(id, 26 | 27 | 58 | 59);
        // Bez adresy (zkrácený payload) se bajty neztratí, jen se neví kam.
        let (remote, port) = protejsek(data, v6).unwrap_or((
            std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED),
            0,
        ));
        let mut net = ctx.net.lock().expect("net totals lock");
        let e = net.entry(NetKey { pid, remote, port }).or_insert((0, 0));
        if recv {
            e.0 += size;
        } else {
            e.1 += size;
        }
        return;
    }
    if record.EventHeader.ProviderId != KERNEL_PROCESS {
        return;
    }

    let data =
        std::slice::from_raw_parts(record.UserData as *const u8, record.UserDataLength as usize);
    let ts = now_unix();
    // Payloady jsou pevný prefix; offsety ale závisí na VERZI eventu:
    // Win10 1809+ (ProcessStart v3, ProcessStop v2) vkládá za ProcessID
    // ještě ProcessSequenceNumber (u64) — ověřeno diagnostikou etwtest,
    // bez posunu vychází z polí smetí. ImageName a spol. jsou dál a mění
    // se častěji — nečteme je.
    let version = record.EventHeader.EventDescriptor.Version;
    match record.EventHeader.EventDescriptor.Id {
        // ProcessStart: ProcessID u32, [SequenceNumber u64 (v3+)],
        // CreateTime FILETIME, ParentProcessID u32.
        1 => {
            let off = if version >= 3 { 20 } else { 12 };
            if data.len() >= off + 4 {
                let pid = u32::from_le_bytes(data[0..4].try_into().unwrap());
                let parent = u32::from_le_bytes(data[off..off + 4].try_into().unwrap());
                let _ = ctx.tx.send(ProcEvent::Start { ts, pid, parent });
            }
        }
        // ProcessStop: ProcessID u32, [SequenceNumber u64 (v2+)],
        // CreateTime FILETIME, ExitTime FILETIME, ExitCode u32.
        2 => {
            let off = if version >= 2 { 28 } else { 20 };
            if data.len() >= off + 4 {
                let pid = u32::from_le_bytes(data[0..4].try_into().unwrap());
                let exit_code = u32::from_le_bytes(data[off..off + 4].try_into().unwrap());
                let _ = ctx.tx.send(ProcEvent::Stop { ts, pid, exit_code });
            }
        }
        _ => {}
    }
}

/// Běžící konzument realtime session. Drop odpojí (ProcessTrace vlákno
/// pak samo skončí).
pub struct Consumer {
    handle: u64,
    /// Kontext musí žít, dokud běží callbacky.
    _ctx: Box<ConsumerCtx>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Consumer {
    /// Odebere nasčítané síťové bajty per protějšek od minulého volání.
    /// Mapa se vymění za prázdnou. Vrací BAJTY za uplynulý interval,
    /// ne B/s — dělení časem patří volajícímu, protože smyčka sampleru
    /// neběží pořád stejně rychle (burst 10 Hz po záseku).
    pub fn take_net(&self) -> NetTotals {
        let mut net = self._ctx.net.lock().expect("net totals lock");
        std::mem::take(&mut *net)
    }
}

impl Drop for Consumer {
    fn drop(&mut self) {
        // SAFETY: handle je z OpenTraceW; CloseTrace odblokuje ProcessTrace.
        unsafe {
            let h = windows::Win32::System::Diagnostics::Etw::PROCESSTRACE_HANDLE {
                Value: self.handle,
            };
            let _ = CloseTrace(h);
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Připojí konzumenta na realtime session; události tečou do kanálu.
pub fn consume(session_name: &str) -> Result<(Receiver<ProcEvent>, Consumer), Error> {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut ctx = Box::new(ConsumerCtx {
        tx,
        net: std::sync::Mutex::new(NetTotals::new()),
    });

    let mut wname: Vec<u16> = session_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut logfile = EVENT_TRACE_LOGFILEW {
        LoggerName: PWSTR(wname.as_mut_ptr()),
        Context: ctx.as_mut() as *mut ConsumerCtx as *mut c_void,
        ..Default::default()
    };
    logfile.Anonymous1.ProcessTraceMode =
        PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
    logfile.Anonymous2.EventRecordCallback = Some(on_event);

    // SAFETY: logfile drží platné ukazatele (wname, ctx) po dobu volání;
    // ctx žije v Consumer po celou dobu běhu vlákna.
    let handle = unsafe { OpenTraceW(&mut logfile) };
    if handle.Value == u64::MAX {
        return Err(Error::Win32 {
            call: "OpenTraceW",
            code: std::io::Error::last_os_error().raw_os_error().unwrap_or(-1),
        });
    }

    let hval = handle.Value;
    let thread = std::thread::Builder::new()
        .name("etw-consume".into())
        .spawn(move || {
            // SAFETY: handle je platný do CloseTrace; ProcessTrace blokuje
            // a vrací se po zavření handle. Chybový návrat = konzument
            // nikdy neběžel — to se MUSÍ objevit v logu.
            unsafe {
                let h =
                    windows::Win32::System::Diagnostics::Etw::PROCESSTRACE_HANDLE { Value: hval };
                let rc = ProcessTrace(&[h], None, None);
                if rc.0 != 0 {
                    tracing::error!(code = rc.0, "ProcessTrace skončil s chybou");
                }
            }
        })
        .map_err(|_| Error::Win32 {
            call: "spawn(etw-consume)",
            code: -1,
        })?;

    Ok((
        rx,
        Consumer {
            handle: hval,
            _ctx: ctx,
            thread: Some(thread),
        },
    ))
}

/// Unix čas.
fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v4(d: [u8; 4], s: [u8; 4], dp: u16, sp: u16) -> Vec<u8> {
        let mut b = vec![0u8; 8];
        b.extend(d);
        b.extend(s);
        b.extend(dp.to_be_bytes());
        b.extend(sp.to_be_bytes());
        b
    }

    #[test]
    fn protejsek_je_ten_venku() {
        let ja = [192, 168, 1, 5];
        let server = [142, 250, 180, 14];
        let chci = Some(("142.250.180.14".parse().unwrap(), 443));
        assert_eq!(protejsek(&v4(server, ja, 443, 51000), false), chci);
        // Přijaté UDP může mít strany prohozené.
        assert_eq!(protejsek(&v4(ja, server, 51000, 443), false), chci);
        // Místní síť: platí daddr, náhodný port klienta se zahodí.
        assert_eq!(
            protejsek(&v4([192, 168, 1, 9], ja, 60000, 445), false),
            Some(("192.168.1.9".parse().unwrap(), 0))
        );
        assert_eq!(protejsek(&[0; 12], false), None);
    }

    #[test]
    fn protejsek_v6_i_mapovana_v4() {
        let mut b = vec![0u8; 8];
        b.extend("::ffff:8.8.8.8".parse::<std::net::Ipv6Addr>().unwrap().octets());
        b.extend("fe80::1".parse::<std::net::Ipv6Addr>().unwrap().octets());
        b.extend(53u16.to_be_bytes());
        b.extend(50000u16.to_be_bytes());
        assert_eq!(
            protejsek(&b, true),
            Some(("8.8.8.8".parse().unwrap(), 53))
        );
    }
}
