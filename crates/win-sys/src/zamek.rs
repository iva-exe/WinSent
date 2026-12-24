//! Zamčená složka služby: plný přístup SYSTEM a správci, ostatní nic.
//!
//! `%ProgramData%` dovoluje běžnému uživateli zakládat složky i soubory,
//! takže všechno, co v ní služba (SYSTEM) čte a píše, by mohl podstrčit:
//! junction místo složky logů, vlastní `config.toml`, cizí `-wal` vedle
//! databáze. Proto se složka při startu ověří a zamkne.
//!
//! Zásady:
//! * nic se nemaže — skutečná složka s cizím vlastníkem se PŘEVEZME
//!   i s obsahem, stranou (přejmenováním) jde jen odkaz a cizí WAL;
//! * kontroluje i nastavuje se přes otevřený handle bez následování
//!   odkazů, takže cestu mezi kontrolou a změnou nejde vyměnit;
//! * práva se dětem nastavují jednotlivě. Automatické dědění Windows
//!   (`SetSecurityInfo`) by šlo i přes junction ven ze složky.

use std::io;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};

use windows::core::{BOOL, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL, LUID};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
    SDDL_REVISION_1, SE_FILE_OBJECT,
};
use windows::Win32::Security::{
    AdjustTokenPrivileges, GetAce, LookupPrivilegeValueW, SetKernelObjectSecurity,
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, DACL_SECURITY_INFORMATION, LUID_AND_ATTRIBUTES,
    OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
    SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::Storage::FileSystem::{
    CreateDirectoryW, GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
const FILE_READ_ATTRIBUTES: u32 = 0x80;
const READ_CONTROL: u32 = 0x0002_0000;
const WRITE_DAC: u32 = 0x0004_0000;
const WRITE_OWNER: u32 = 0x0008_0000;
/// ACCESS_ALLOWED_ACE_TYPE.
const ACE_POVOLIT: u8 = 0;

/// Přípona věcí odložených stranou.
pub const STRANOU: &str = "odlozeno";
/// Stropy průchodu obsahem — složka služby má desítky souborů.
const HLOUBKA: u32 = 8;
const POLOZEK: usize = 20_000;

/// Co se při zamykání dělo — volající to zapíše do logu.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Vysledek {
    /// Položky převzaté od cizího vlastníka.
    pub prevzato: u32,
    /// Odkazy a cizí WAL odložené stranou (původní cesta).
    pub odlozeno: Vec<PathBuf>,
    /// Co se zamknout nepodařilo, a proč.
    pub potize: Vec<String>,
}

/// Komu se věří a co se nastavuje. Oddělené kvůli testům: ty běží pod
/// běžným účtem a na Administrators vlastnictví převést nemůžou.
struct Pravidla {
    /// Účty (SID), které smí být vlastníkem i v DACL.
    duveryhodni: Vec<String>,
    /// Nový vlastník převzatých věcí.
    vlastnik: String,
}

const SYSTEM: &str = "S-1-5-18";
const SPRAVCI: &str = "S-1-5-32-544";

impl Pravidla {
    fn sluzby() -> Pravidla {
        Pravidla {
            duveryhodni: vec![SYSTEM.into(), SPRAVCI.into()],
            vlastnik: SPRAVCI.into(),
        }
    }

    fn duveryhodny(&self, sid: &str) -> bool {
        self.duveryhodni.iter().any(|d| d == sid)
    }

    /// SDDL: „P" vypíná dědění shora, `OICI` předává práva dovnitř.
    fn sddl(&self, slozka: bool, prevzit: bool) -> String {
        let mut s = String::new();
        if prevzit {
            s.push_str(&format!("O:{}", self.vlastnik));
        }
        s.push_str("D:P");
        for d in &self.duveryhodni {
            let dedi = if slozka { "OICI" } else { "" };
            s.push_str(&format!("(A;{dedi};FA;;;{d})"));
        }
        s
    }
}

/// Zamkne složku i s obsahem; když není, založí ji už zamčenou.
///
/// Chyba = složka není v pořádku (volající ji zapíše, službu nezastaví).
pub fn zajisti_slozku(cesta: &Path) -> io::Result<Vysledek> {
    let _prava = Opravneni::zapnout();
    zajisti(cesta, &Pravidla::sluzby(), true)
}

/// Jako `zajisti_slozku`, ale bez procházení obsahu — pro složku uvnitř
/// už zamčeného rodiče, která se kontroluje při každém použití. Cizího
/// vlastníka nepřebírá, odkaz neodkládá: obojí je chyba.
pub fn zamkni_slozku(cesta: &Path) -> io::Result<()> {
    let p = Pravidla::sluzby();
    match zaloz(cesta, &p) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let stav = Stav::cti(cesta)?;
    if stav.odkaz || !stav.slozka {
        return Err(chyba(cesta, "není obyčejná složka"));
    }
    if !p.duveryhodny(&stav.vlastnik) {
        return Err(chyba(cesta, "vlastníkem není SYSTEM ani správci"));
    }
    if !stav.jen_pro(&p) {
        nastav(cesta, &p.sddl(true, false), false)?;
    }
    Ok(())
}

/// Skutečná složka (ne odkaz) vlastněná SYSTEM nebo správci?
pub fn over_slozku(cesta: &Path) -> io::Result<()> {
    let stav = Stav::cti(cesta)?;
    if stav.odkaz || !stav.slozka {
        return Err(chyba(cesta, "není obyčejná složka"));
    }
    if !Pravidla::sluzby().duveryhodny(&stav.vlastnik) {
        return Err(chyba(cesta, "vlastníkem není SYSTEM ani správci"));
    }
    Ok(())
}

/// Je to složka, do které se dostane jen SYSTEM a správci?
pub fn je_zamcena(cesta: &Path) -> bool {
    let p = Pravidla::sluzby();
    Stav::cti(cesta).is_ok_and(|s| {
        s.slozka && !s.odkaz && p.duveryhodny(&s.vlastnik) && s.jen_pro(&p)
    })
}

/// Zamkne jen soubory databáze (hlavní soubor, `-wal`, `-shm`) ve složce,
/// která patří uživateli a zamknout ji nejde. Cizí WAL vedle naší
/// databáze jde stranou, viz `cizi_doprovod`.
pub fn zajisti_databazi(db: &Path) -> io::Result<Vysledek> {
    let _prava = Opravneni::zapnout();
    zajisti_db(db, &Pravidla::sluzby())
}

fn zajisti_db(db: &Path, p: &Pravidla) -> io::Result<Vysledek> {
    let mut v = Vysledek::default();
    let mut soubory: Vec<PathBuf> = DOPROVOD
        .iter()
        .map(|k| PathBuf::from(format!("{}{k}", db.display())))
        .collect();
    soubory.retain(|s| std::fs::symlink_metadata(s).is_ok());
    // Doprovodné soubory dřív: rozhoduje vlastník databáze PŘED převzetím.
    for s in &soubory {
        if cizi_doprovod(s, p) {
            stranou(s)?;
            v.odlozeno.push(s.clone());
        }
    }
    soubory.push(db.to_path_buf());
    for s in soubory {
        if std::fs::symlink_metadata(&s).is_ok() {
            polozka(&s, p, &mut v);
        }
    }
    Ok(v)
}

fn chyba(cesta: &Path, co: &str) -> io::Error {
    io::Error::other(format!("{}: {co}", cesta.display()))
}

fn win(call: &str, e: windows::core::Error) -> io::Error {
    // HRESULT z Win32 chyby → původní kód, ať `kind()` funguje.
    let kod = e.code().0 as u32;
    if kod & 0xFFFF_0000 == 0x8007_0000 {
        return io::Error::from_raw_os_error((kod & 0xFFFF) as i32);
    }
    io::Error::other(format!("{call}: {e}"))
}

fn zajisti(cesta: &Path, p: &Pravidla, obsah: bool) -> io::Result<Vysledek> {
    let mut v = Vysledek::default();
    // Víc pokusů: mezi odložením odkazu a založením složky může někdo
    // v nezamčeném rodiči založit další.
    for _ in 0..5 {
        let stav = match Stav::cti(cesta) {
            Ok(s) => s,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                match zaloz(cesta, p) {
                    Ok(()) => return Ok(v),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(e),
                }
            }
            Err(e) => return Err(e),
        };
        if stav.odkaz {
            stranou(cesta)?;
            v.odlozeno.push(cesta.to_path_buf());
            continue;
        }
        if !stav.slozka {
            return Err(chyba(cesta, "na místě složky leží soubor"));
        }
        let cizi = !p.duveryhodny(&stav.vlastnik);
        if cizi || !stav.jen_pro(p) {
            nastav(cesta, &p.sddl(true, cizi), cizi)?;
            v.prevzato += cizi as u32;
        }
        if obsah {
            let mut zbyva = POLOZEK;
            projdi(cesta, p, &mut v, 0, &mut zbyva);
        }
        return Ok(v);
    }
    Err(chyba(cesta, "složku někdo opakovaně nahrazuje odkazem"))
}

/// Projde obsah už zamčené složky. Odkazy nenásleduje.
fn projdi(slozka: &Path, p: &Pravidla, v: &mut Vysledek, hloubka: u32, zbyva: &mut usize) {
    if hloubka > HLOUBKA {
        v.potize.push(format!("{}: příliš hluboko", slozka.display()));
        return;
    }
    let rd = match std::fs::read_dir(slozka) {
        Ok(rd) => rd,
        Err(e) => {
            v.potize.push(format!("{}: {e}", slozka.display()));
            return;
        }
    };
    let mut cesty: Vec<PathBuf> = Vec::new();
    for e in rd.flatten() {
        if *zbyva == 0 {
            v.potize.push(format!("{}: příliš mnoho položek", slozka.display()));
            break;
        }
        *zbyva -= 1;
        cesty.push(e.path());
    }
    // WAL dřív než databáze: rozhoduje, komu patřila PŘED převzetím.
    cesty.retain(|c| {
        if !cizi_doprovod(c, p) {
            return true;
        }
        match stranou(c) {
            Ok(()) => v.odlozeno.push(c.clone()),
            Err(e) => v.potize.push(format!("{}: {e}", c.display())),
        }
        false
    });
    for c in cesty {
        if polozka(&c, p, v) {
            projdi(&c, p, v, hloubka + 1, zbyva);
        }
    }
}

/// Srovná jednu položku; `true` = skutečná složka, do které se má jít.
fn polozka(cesta: &Path, p: &Pravidla, v: &mut Vysledek) -> bool {
    let stav = match Stav::cti(cesta) {
        Ok(s) => s,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return false,
        Err(e) => {
            v.potize.push(format!("{}: {e}", cesta.display()));
            return false;
        }
    };
    if stav.odkaz {
        // Už odložený odkaz (nebo jiný bez jména služby) se nechává být.
        if !je_stranou(cesta) {
            match stranou(cesta) {
                Ok(()) => v.odlozeno.push(cesta.to_path_buf()),
                Err(e) => v.potize.push(format!("{}: {e}", cesta.display())),
            }
        }
        return false;
    }
    // Pevný odkaz: práva patří souboru, ne jménu — změnila by se i tam,
    // kam odkaz vede (klidně soubor Windows).
    if !stav.slozka && stav.odkazu > 1 {
        v.potize
            .push(format!("{}: soubor má víc jmen, práva se nemění", cesta.display()));
        return false;
    }
    let cizi = !p.duveryhodny(&stav.vlastnik);
    if cizi || !stav.jen_pro(p) {
        if let Err(e) = nastav(cesta, &p.sddl(stav.slozka, cizi), cizi) {
            v.potize.push(format!("{}: {e}", cesta.display()));
            return false;
        }
        v.prevzato += cizi as u32;
    }
    stav.slozka
}

/// Přípony souborů, které si SQLite drží vedle databáze.
const DOPROVOD: &[&str] = &["-wal", "-shm", "-journal"];

/// Podstrčený WAL: databáze je naše, ale soubor vedle ní založil někdo
/// jiný. SQLite by ho při otevření přehrál do databáze, takže by se do
/// ní dostal cizí obsah. Když je cizí i databáze (obnovená ze zálohy),
/// patří k sobě a převezmou se oba.
fn cizi_doprovod(cesta: &Path, p: &Pravidla) -> bool {
    let s = cesta.to_string_lossy();
    let Some(db) = DOPROVOD.iter().find_map(|k| s.strip_suffix(k)) else {
        return false;
    };
    let cizi = |c: &Path| Stav::cti(c).map(|s| !p.duveryhodny(&s.vlastnik));
    matches!(
        (cizi(cesta), cizi(Path::new(db))),
        (Ok(true), Ok(false)) | (Ok(true), Err(_))
    )
}

fn je_stranou(cesta: &Path) -> bool {
    cesta
        .extension()
        .is_some_and(|e| e.to_string_lossy().starts_with(STRANOU))
}

/// Přejmenuje položku vedle (`jméno.odlozeno-<čas>`). Přejmenování
/// odkazu hýbe jen odkazem, ne cílem.
pub fn stranou(cesta: &Path) -> io::Result<()> {
    let cas = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let mut jmeno = cesta.as_os_str().to_os_string();
    jmeno.push(format!(".{STRANOU}-{cas}"));
    std::fs::rename(cesta, PathBuf::from(jmeno))
}

/// Co je na cestě a komu to patří — z jednoho handlu.
struct Stav {
    slozka: bool,
    odkaz: bool,
    /// Kolik jmen soubor má (pevné odkazy).
    odkazu: u32,
    vlastnik: String,
    /// SIDy, kterým DACL něco povoluje; `None` = DACL chybí (smí každý)
    /// nebo obsahuje něco jiného než povolení.
    povoleni: Option<Vec<String>>,
}

impl Stav {
    fn cti(cesta: &Path) -> io::Result<Stav> {
        let f = otevri(cesta, READ_CONTROL | FILE_READ_ATTRIBUTES)?;
        let m = f.metadata()?;
        let h = HANDLE(f.as_raw_handle());
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: handle patří otevřenému `f`, `info` je lokální.
        unsafe { GetFileInformationByHandle(h, &mut info) }
            .map_err(|e| win("GetFileInformationByHandle", e))?;
        let (vlastnik, povoleni) = prava(h)?;
        Ok(Stav {
            slozka: m.file_attributes() & 0x10 != 0,
            odkaz: m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0,
            odkazu: info.nNumberOfLinks,
            vlastnik,
            povoleni,
        })
    }

    fn jen_pro(&self, p: &Pravidla) -> bool {
        self.povoleni
            .as_ref()
            .is_some_and(|k| !k.is_empty() && k.iter().all(|s| p.duveryhodny(s)))
    }
}

/// Otevře soubor i složku bez následování odkazu.
fn otevri(cesta: &Path, pristup: u32) -> io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .access_mode(pristup)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(cesta)
}

fn sid_text(sid: PSID) -> Option<String> {
    let mut s = PWSTR::null();
    // SAFETY: `sid` je platný (volající), řetězec od API se uvolní.
    unsafe {
        ConvertSidToStringSidW(sid, &mut s).ok()?;
        let t = s.to_string().ok();
        let _ = LocalFree(Some(HLOCAL(s.0 as *mut _)));
        t
    }
}

fn prava(h: HANDLE) -> io::Result<(String, Option<Vec<String>>)> {
    let mut vlastnik = PSID::default();
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: deskriptor od GetSecurityInfo se uvolní až po přečtení
    // vlastníka a DACL, na které ukazuje. ACE se čtou podle AceCount.
    unsafe {
        GetSecurityInfo(
            h,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            Some(&mut vlastnik),
            None,
            Some(&mut dacl),
            None,
            Some(&mut sd),
        )
        .ok()
        .map_err(|e| win("GetSecurityInfo", e))?;
        let jmeno = sid_text(vlastnik);
        let povoleni = if dacl.is_null() {
            None
        } else {
            let mut out = Some(Vec::new());
            for i in 0..(*dacl).AceCount as u32 {
                let mut ace: *mut core::ffi::c_void = std::ptr::null_mut();
                let sid = GetAce(dacl, i, &mut ace).ok().and_then(|()| {
                    let hl = &*(ace as *const ACE_HEADER);
                    if hl.AceType != ACE_POVOLIT {
                        return None;
                    }
                    let a = ace as *const ACCESS_ALLOWED_ACE;
                    sid_text(PSID(std::ptr::addr_of!((*a).SidStart) as *mut _))
                });
                match (sid, out.as_mut()) {
                    (Some(s), Some(o)) => o.push(s),
                    _ => {
                        out = None;
                        break;
                    }
                }
            }
            out
        };
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        match jmeno {
            Some(j) => Ok((j, povoleni)),
            None => Err(io::Error::other("vlastníka nejde přečíst")),
        }
    }
}

/// Deskriptor sestavený ze SDDL; uvolní se sám.
struct Deskriptor(PSECURITY_DESCRIPTOR);

impl Deskriptor {
    fn ze_sddl(sddl: &str) -> io::Result<Deskriptor> {
        let w: Vec<u16> = sddl.encode_utf16().chain([0]).collect();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: NUL-ukončený vstup, výstup uvolní Drop.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(w.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
        }
        .map_err(|e| win("ConvertStringSecurityDescriptor", e))?;
        Ok(Deskriptor(sd))
    }
}

impl Drop for Deskriptor {
    fn drop(&mut self) {
        // SAFETY: paměť alokovalo API přes LocalAlloc.
        let _ = unsafe { LocalFree(Some(HLOCAL(self.0 .0))) };
    }
}

fn nastav(cesta: &Path, sddl: &str, vlastnik: bool) -> io::Result<()> {
    let sd = Deskriptor::ze_sddl(sddl)?;
    let pristup = READ_CONTROL | FILE_READ_ATTRIBUTES | WRITE_DAC;
    let f = otevri(cesta, pristup | if vlastnik { WRITE_OWNER } else { 0 })?;
    // Znovu z téhož handlu, na kterém se práva mění: odkaz by tu být
    // neměl, ale cizí složku mohl vlastník mezitím vyměnit.
    if f.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(chyba(cesta, "místo složky je tu odkaz"));
    }
    let mut co = DACL_SECURITY_INFORMATION;
    if vlastnik {
        co |= OWNER_SECURITY_INFORMATION;
    }
    // SAFETY: handle patří `f`, deskriptor žije do konce funkce.
    unsafe { SetKernelObjectSecurity(HANDLE(f.as_raw_handle()), co, sd.0) }
        .map_err(|e| win("SetKernelObjectSecurity", e))
}

/// Založí složku rovnou se zamčenými právy.
fn zaloz(cesta: &Path, p: &Pravidla) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let sd = Deskriptor::ze_sddl(&p.sddl(true, false))?;
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0 .0,
        bInheritHandle: BOOL(0),
    };
    let w: Vec<u16> = cesta.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: NUL-ukončená cesta, `sa` i deskriptor žijí po dobu volání.
    unsafe { CreateDirectoryW(PCWSTR(w.as_ptr()), Some(&sa)) }
        .map_err(|e| win("CreateDirectoryW", e))
}

/// Oprávnění pro převzetí cizí složky. LocalSystem i elevovaný správce
/// je v tokenu mají, jen vypnutá. Zapnou se na dobu zamykání.
struct Opravneni {
    token: HANDLE,
    puvodni: Vec<TOKEN_PRIVILEGES>,
}

impl Opravneni {
    /// `None` = token je nemá nebo nejde upravit; zamykání se zkusí
    /// i tak a případně skončí chybou.
    fn zapnout() -> Option<Opravneni> {
        let mut token = HANDLE::default();
        // SAFETY: token se zavře v Drop; struktury jsou lokální.
        unsafe {
            OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
                &mut token,
            )
            .ok()?;
            let mut o = Opravneni {
                token,
                puvodni: Vec::new(),
            };
            for jmeno in [
                windows::core::w!("SeTakeOwnershipPrivilege"),
                windows::core::w!("SeRestorePrivilege"),
                windows::core::w!("SeBackupPrivilege"),
            ] {
                let mut luid = LUID::default();
                if LookupPrivilegeValueW(None, jmeno, &mut luid).is_err() {
                    continue;
                }
                let nove = TOKEN_PRIVILEGES {
                    PrivilegeCount: 1,
                    Privileges: [LUID_AND_ATTRIBUTES {
                        Luid: luid,
                        Attributes: SE_PRIVILEGE_ENABLED,
                    }],
                };
                let mut stare = TOKEN_PRIVILEGES::default();
                let mut dl = 0u32;
                let ok = AdjustTokenPrivileges(
                    token,
                    false,
                    Some(&nove),
                    std::mem::size_of::<TOKEN_PRIVILEGES>() as u32,
                    Some(&mut stare),
                    Some(&mut dl),
                );
                // Vrácená struktura nese jen to, co se opravdu změnilo.
                if ok.is_ok() && stare.PrivilegeCount == 1 {
                    o.puvodni.push(stare);
                }
            }
            Some(o)
        }
    }
}

impl Drop for Opravneni {
    fn drop(&mut self) {
        // SAFETY: token je náš a otevřený; zavírá se jednou.
        unsafe {
            for p in &self.puvodni {
                let _ = AdjustTokenPrivileges(self.token, false, Some(p), 0, None, None);
            }
            let _ = CloseHandle(self.token);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Účet, pod kterým test běží — vlastník čerstvého souboru.
    fn ja(slozka: &Path) -> String {
        let f = slozka.join("kdo-jsem");
        std::fs::write(&f, b"x").expect("zápis");
        let v = Stav::cti(&f).expect("stav").vlastnik;
        let _ = std::fs::remove_file(&f);
        v
    }

    fn temp(jmeno: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("winsent-zamek-{jmeno}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("dočasná složka");
        d
    }

    /// Jako pravidla služby, jen navíc věří účtu testu.
    fn pravidla(me: &str) -> Pravidla {
        Pravidla {
            duveryhodni: vec![SYSTEM.into(), me.into()],
            vlastnik: me.into(),
        }
    }

    /// Pravidla, podle kterých je všechno od testu „cizí" (vlastník se
    /// po převzetí nezmění, ale projde se celá cesta převzetí).
    fn cizi(me: &str) -> Pravidla {
        Pravidla {
            duveryhodni: vec![SYSTEM.into()],
            vlastnik: me.into(),
        }
    }

    fn junction(odkaz: &Path, cil: &Path) -> bool {
        std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(odkaz)
            .arg(cil)
            .output()
            .is_ok_and(|o| o.status.success())
    }

    fn odlozene(slozka: &Path) -> usize {
        std::fs::read_dir(slozka)
            .expect("výpis")
            .flatten()
            .filter(|e| je_stranou(&e.path()))
            .count()
    }

    #[test]
    fn nova_slozka_vznikne_zamcena_a_obsah_zdedi() {
        let z = temp("nova");
        let me = ja(&z);
        let p = pravidla(&me);
        let d = z.join("data");
        let v = zajisti(&d, &p, true).expect("založení");
        assert_eq!(v, Vysledek::default());
        assert!(Stav::cti(&d).expect("stav").jen_pro(&p));
        std::fs::write(d.join("a.txt"), b"x").expect("zápis");
        assert!(Stav::cti(&d.join("a.txt")).expect("stav").jen_pro(&p));
        let _ = std::fs::remove_dir_all(&z);
    }

    // Skutečná složka se zamkne i s obsahem a nic se z ní neztratí.
    #[test]
    fn existujici_slozka_se_zamkne_a_data_zustanou() {
        let z = temp("stara");
        let me = ja(&z);
        let p = pravidla(&me);
        let d = z.join("data");
        std::fs::create_dir_all(d.join("logs")).expect("složka");
        std::fs::write(d.join("syswatch.db"), b"historie").expect("zápis");
        std::fs::write(d.join("logs").join("svc.log"), b"log").expect("zápis");
        assert!(!Stav::cti(&d).expect("stav").jen_pro(&p), "dědí i Users nebo správce");
        let v = zajisti(&d, &p, true).expect("zamčení");
        assert!(v.odlozeno.is_empty() && v.potize.is_empty(), "{v:?}");
        for c in ["", "syswatch.db", "logs", r"logs\svc.log"] {
            assert!(Stav::cti(&d.join(c)).expect("stav").jen_pro(&p), "{c}");
        }
        assert_eq!(std::fs::read(d.join("syswatch.db")).expect("čtení"), b"historie");
        // Podruhé už není co měnit.
        assert_eq!(zajisti(&d, &p, true).expect("podruhé"), Vysledek::default());
        let _ = std::fs::remove_dir_all(&z);
    }

    // Cizí vlastník: převezme se všechno, nic nejde stranou.
    #[test]
    fn cizi_slozka_se_prevezme() {
        let z = temp("cizi");
        let me = ja(&z);
        let d = z.join("data");
        std::fs::create_dir_all(&d).expect("složka");
        std::fs::write(d.join("syswatch.db"), b"historie").expect("zápis");
        std::fs::write(d.join("syswatch.db-wal"), b"posledni").expect("zápis");
        let mut p = cizi(&me);
        // V DACL účet testu zůstat musí, jinak by po sobě neuklidil.
        let v = {
            let sddl = pravidla(&me).sddl(true, true);
            nastav(&d, &sddl, true).expect("převzetí složky");
            p.duveryhodni.push(me.clone());
            zajisti(&d, &p, true).expect("obsah")
        };
        assert!(v.odlozeno.is_empty() && v.potize.is_empty(), "{v:?}");
        assert_eq!(std::fs::read(d.join("syswatch.db")).expect("čtení"), b"historie");
        assert_eq!(std::fs::read(d.join("syswatch.db-wal")).expect("čtení"), b"posledni");
        let _ = std::fs::remove_dir_all(&z);
    }

    // Junction místo složky: stranou jde odkaz, cíl zůstane netknutý.
    #[test]
    fn odkaz_jde_stranou_cil_zustane() {
        let z = temp("odkaz");
        let me = ja(&z);
        let p = pravidla(&me);
        let cil = z.join("cil");
        std::fs::create_dir_all(&cil).expect("složka");
        std::fs::write(cil.join("cizi.txt"), b"x").expect("zápis");
        let d = z.join("data");
        if junction(&d, &cil) {
            assert!(over_slozku(&d).is_err());
            assert!(!je_zamcena(&d));
            let v = zajisti(&d, &p, true).expect("založení vedle");
            assert_eq!(v.odlozeno, vec![d.clone()]);
            assert_eq!(odlozene(&z), 1);
            assert!(Stav::cti(&d).is_ok_and(|s| s.slozka && !s.odkaz && s.jen_pro(&p)));
            assert!(cil.join("cizi.txt").exists());
            assert!(!Stav::cti(&cil).expect("stav").jen_pro(&p), "práva cíle se nemění");
            // Odkaz uvnitř složky dopadne stejně a podruhé už se nehýbe.
            if junction(&d.join("logs"), &cil) {
                assert_eq!(zajisti(&d, &p, true).expect("obsah").odlozeno.len(), 1);
                assert!(!d.join("logs").exists());
                assert!(zajisti(&d, &p, true).expect("podruhé").odlozeno.is_empty());
            }
            assert!(!Stav::cti(&cil).expect("stav").jen_pro(&p));
        }
        uklid_odkazu(&d);
        uklid_odkazu(&z);
        let _ = std::fs::remove_dir_all(&z);
    }

    fn uklid_odkazu(slozka: &Path) {
        for e in std::fs::read_dir(slozka).into_iter().flatten().flatten() {
            if je_stranou(&e.path()) {
                let _ = std::fs::remove_dir(e.path());
            }
        }
    }

    // Cizí WAL vedle naší databáze jde stranou, ne do historie.
    #[test]
    fn cizi_wal_jde_stranou() {
        let z = temp("wal");
        let me = ja(&z);
        let db = z.join("syswatch.db");
        let wal = z.join("syswatch.db-wal");
        std::fs::write(&wal, b"cizi").expect("zápis");
        // Databáze chybí: WAL od cizího účtu nemá k čemu patřit.
        assert!(cizi_doprovod(&wal, &cizi(&me)));
        assert!(!cizi_doprovod(&wal, &pravidla(&me)), "vlastní WAL se nehýbe");
        // Cizí databáze i s WAL (obnova ze zálohy) patří k sobě.
        std::fs::write(&db, b"db").expect("zápis");
        assert!(!cizi_doprovod(&wal, &cizi(&me)));
        assert!(!cizi_doprovod(&db, &cizi(&me)));
        std::fs::remove_file(&db).expect("smazat");
        let v = zajisti_db(&db, &cizi(&me)).expect("databáze");
        assert_eq!(v.odlozeno, vec![wal.clone()]);
        assert!(!wal.exists());
        assert_eq!(odlozene(&z), 1);
        let _ = std::fs::remove_dir_all(&z);
    }

    // Pevný odkaz: práva by se změnila i na druhém konci.
    #[test]
    fn pevny_odkaz_se_nechava() {
        let z = temp("pevny");
        let me = ja(&z);
        let p = pravidla(&me);
        let venku = z.join("venku.txt");
        std::fs::write(&venku, b"x").expect("zápis");
        let d = z.join("data");
        std::fs::create_dir_all(&d).expect("složka");
        if std::fs::hard_link(&venku, d.join("svc.log")).is_ok() {
            let v = zajisti(&d, &p, true).expect("zamčení");
            assert_eq!(v.potize.len(), 1, "{v:?}");
            assert!(!Stav::cti(&venku).expect("stav").jen_pro(&p));
        }
        let _ = std::fs::remove_dir_all(&z);
    }

    #[test]
    fn soubor_misto_slozky_je_chyba() {
        let z = temp("soubor");
        let me = ja(&z);
        let f = z.join("data");
        std::fs::write(&f, b"x").expect("zápis");
        assert!(zajisti(&f, &pravidla(&me), true).is_err());
        assert!(f.exists());
        let _ = std::fs::remove_dir_all(&z);
    }

    #[test]
    fn sddl_bez_beznych_uzivatelu() {
        let p = Pravidla::sluzby();
        assert_eq!(
            p.sddl(true, true),
            "O:S-1-5-32-544D:P(A;OICI;FA;;;S-1-5-18)(A;OICI;FA;;;S-1-5-32-544)"
        );
        assert_eq!(p.sddl(false, false), "D:P(A;;FA;;;S-1-5-18)(A;;FA;;;S-1-5-32-544)");
    }
}
