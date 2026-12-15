//! Extrakce ikony aplikace z .exe (SPEC kap. 9 — vizuál). Vrací syrové
//! RGBA pixely; PNG kódování neřešíme, UI si je vykreslí na canvas.
//!
//! POMALÉ (GDI + shell) — volá se výhradně z background vlákna identity,
//! jednou na aplikaci, výsledek se cachuje.

use std::os::windows::ffi::OsStrExt;

use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
};
use windows::Win32::UI::Shell::{
    ExtractIconExW, SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

/// Ikona jako RGBA (šířka, výška, bajty top-down RGBA).
pub struct IconRgba {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

/// Extrahuje ikonu binárky. None = nemá ikonu / nelze načíst.
///
/// Generická ikona Windows („okýnko“ pro .exe bez vlastní ikony) se
/// počítá jako žádná ikona: v seznamu vypadá jako závada a schovala by
/// lepší záložní zdroje (logo balíčku, DisplayIcon, zástupce, …), které
/// volající zkouší až po None.
pub fn extract(path: &str) -> Option<IconRgba> {
    extract_raw(path).filter(|i| !je_genericka(i))
}

fn extract_raw(path: &str) -> Option<IconRgba> {
    // Samostatný .ico — hodně instalátorů (FabFilter, balenaEtcher,
    // League of Legends…) míří DisplayIconem právě sem. Není to PE
    // soubor, takže by resource cesta níž selhala.
    if std::path::Path::new(path)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ico"))
    {
        if let Some(i) = extract_ico(path) {
            return Some(i);
        }
    }
    // PŘEDNOSTNĚ z PE resource: služba běží jako SYSTEM v session 0,
    // kde shell (SHGetFileInfo) vrací GENERICKOU ikonu — proto dřív
    // většina aplikací dostala default „okýnko". Čtení resource na
    // shellu ani na session nezávisí.
    if let Some(i) = extract_pe(path) {
        return Some(i);
    }
    let wide: Vec<u16> = std::path::Path::new(path)
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    // SAFETY: shell/GDI sekvence; HICON i HBITMAP se vždy uvolní.
    unsafe {
        let mut info = SHFILEINFOW::default();
        let ok = SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            Default::default(),
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if ok == 0 || info.hIcon.is_invalid() {
            return None;
        }
        let result = icon_to_rgba(info.hIcon);
        let _ = DestroyIcon(info.hIcon);
        result
    }
}

/// Ikona ze samostatného `.ico` souboru. `LoadImage` čte soubor
/// přímo (LR_LOADFROMFILE), takže nepotřebuje shell ani session.
pub fn extract_ico(path: &str) -> Option<IconRgba> {
    use windows::Win32::UI::WindowsAndMessaging::{
        LoadImageW, IMAGE_ICON, LR_DEFAULTSIZE, LR_LOADFROMFILE,
    };
    let wide: Vec<u16> = std::path::Path::new(path)
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: HICON z LoadImage vždy uvolníme; buffer žije po volání.
    unsafe {
        let handle = LoadImageW(
            None,
            PCWSTR(wide.as_ptr()),
            IMAGE_ICON,
            32,
            32,
            LR_LOADFROMFILE | LR_DEFAULTSIZE,
        )
        .ok()?;
        let hicon = HICON(handle.0);
        if hicon.is_invalid() {
            return None;
        }
        let result = icon_to_rgba(hicon);
        let _ = DestroyIcon(hicon);
        result
    }
}

/// Jméno skupiny ikon z EnumResourceNamesW: číselné (MAKEINTRESOURCE)
/// nebo vlastní kopie řetězce s koncovou nulou.
enum GroupName {
    Id(u16),
    Str(Vec<u16>),
}

/// Ikona přímo z PE resource binárky (RT_GROUP_ICON → nejlepší
/// velikost → RT_ICON → HICON). Funguje i v session 0 (služba),
/// protože nesahá na shell ani na ikonové cache.
pub fn extract_pe(path: &str) -> Option<IconRgba> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::FreeLibrary;
    use windows::Win32::System::LibraryLoader::{
        EnumResourceNamesW, FindResourceW, LoadLibraryExW, LoadResource, LockResource,
        SizeofResource, LOAD_LIBRARY_AS_DATAFILE, LOAD_LIBRARY_AS_IMAGE_RESOURCE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateIconFromResourceEx, LookupIconIdFromDirectoryEx, LR_DEFAULTCOLOR, RT_GROUP_ICON,
        RT_ICON,
    };

    let wide: Vec<u16> = std::path::Path::new(path)
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    // Callback pro EnumResourceNamesW — vezme PRVNÍ group icon
    // (u .exe je to ikona aplikace) a uloží její jméno do kontextu.
    //
    // Řetězcové jméno (Inno/Delphi `MAINICON`, Qt `IDI_ICON1`) se musí
    // zkopírovat TADY. Systém ho pro callback skládá do dočasného bufferu
    // na heapu (v PE leží s délkou, bez koncové nuly) a po skončení
    // enumerace ho uvolní. Dřív se ukládal jen ukazatel a FindResourceW
    // pak četl uvolněnou paměť — ve službě, kde ostatní vlákna souběžně
    // alokují, to znamenalo občas cizí jméno a generickou ikonu.
    unsafe extern "system" fn first_name(
        _module: windows::Win32::Foundation::HMODULE,
        _ty: PCWSTR,
        name: PCWSTR,
        param: isize,
    ) -> windows::core::BOOL {
        let slot = param as *mut Option<GroupName>;
        if !slot.is_null() {
            *slot = Some(if (name.0 as usize) >> 16 == 0 {
                GroupName::Id(name.0 as usize as u16)
            } else {
                let mut v = name.as_wide().to_vec();
                v.push(0);
                GroupName::Str(v)
            });
        }
        // false = přestat enumerovat (máme první).
        false.into()
    }

    // SAFETY: modul se načítá jen jako data (nespouští se žádný kód),
    // handle se vždy uvolní; ukazatele z LockResource žijí po dobu
    // modulu (jméno z enumerace ne — to si kopírujeme, viz výš).
    unsafe {
        let module = LoadLibraryExW(
            PCWSTR(wide.as_ptr()),
            None,
            LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE,
        )
        .ok()?;

        let mut group_name: Option<GroupName> = None;
        let _ = EnumResourceNamesW(
            Some(module),
            RT_GROUP_ICON,
            Some(first_name),
            &mut group_name as *mut Option<GroupName> as isize,
        );
        let Some(group_name) = group_name else {
            let _ = FreeLibrary(module);
            return None;
        };
        // Číslo jako MAKEINTRESOURCE, řetězec z vlastní kopie — ta žije
        // do konce funkce, tedy i přes volání FindResourceW.
        let group_ptr = match &group_name {
            GroupName::Id(id) => PCWSTR(*id as usize as *const u16),
            GroupName::Str(v) => PCWSTR(v.as_ptr()),
        };

        let result = (|| {
            // Group icon direktář → id nejlepší varianty pro 32×32.
            let group = FindResourceW(Some(module), group_ptr, RT_GROUP_ICON);
            if group.is_invalid() {
                return None;
            }
            let g_res = LoadResource(Some(module), group).ok()?;
            let g_ptr = LockResource(g_res) as *const u8;
            if g_ptr.is_null() {
                return None;
            }
            let g_len = SizeofResource(Some(module), group) as usize;
            let dir = std::slice::from_raw_parts(g_ptr, g_len);
            let id = LookupIconIdFromDirectoryEx(dir.as_ptr(), true, 32, 32, LR_DEFAULTCOLOR);
            if id == 0 {
                return None;
            }

            // Konkrétní ikona podle id (id je číselné → PCWSTR z čísla).
            let icon = FindResourceW(Some(module), PCWSTR(id as u16 as *const u16), RT_ICON);
            if icon.is_invalid() {
                return None;
            }
            let i_res = LoadResource(Some(module), icon).ok()?;
            let i_ptr = LockResource(i_res) as *const u8;
            if i_ptr.is_null() {
                return None;
            }
            let i_len = SizeofResource(Some(module), icon) as usize;
            let bytes = std::slice::from_raw_parts(i_ptr, i_len);
            // 0x00030000 = verze formátu ikony (dokumentovaná konstanta).
            let hicon =
                CreateIconFromResourceEx(bytes, true, 0x0003_0000, 32, 32, LR_DEFAULTCOLOR).ok()?;
            let rgba = icon_to_rgba(hicon);
            let _ = DestroyIcon(hicon);
            rgba
        })();

        let _ = FreeLibrary(module);
        result
    }
}

/// Extrahuje ikonu podle DisplayIcon spec z registru: `cesta[,index]`,
/// s uvozovkami a env proměnnými (`%SystemRoot%\…`). Fallback zdroj,
/// když .exe procesu vlastní ikonu nemá (SPEC 5.2 — DisplayIcon).
pub fn extract_spec(spec: &str) -> Option<IconRgba> {
    // "cesta,index" — index oddělený poslední čárkou (cesta může mít čárky
    // jen výjimečně; DisplayIcon formát je takto definovaný).
    let (raw_path, index) = match spec.rsplit_once(',') {
        Some((p, idx)) => match idx.trim().parse::<i32>() {
            Ok(i) => (p, i),
            Err(_) => (spec, 0),
        },
        None => (spec, 0),
    };
    let path = expand_env(raw_path.trim().trim_matches('"'));
    if path.is_empty() {
        return None;
    }

    // Bez indexu zkusit shell (umí .ico, .exe, asociace) — pak ExtractIconEx.
    if index == 0 {
        if let Some(icon) = extract(&path) {
            return Some(icon);
        }
    }
    let wide: Vec<u16> = std::path::Path::new(&path)
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: HICON z ExtractIconEx vždy uvolníme.
    unsafe {
        let mut hicon = HICON::default();
        let got = ExtractIconExW(PCWSTR(wide.as_ptr()), index, Some(&mut hicon), None, 1);
        if got == 0 || hicon.is_invalid() {
            return None;
        }
        let result = icon_to_rgba(hicon);
        let _ = DestroyIcon(hicon);
        result.filter(|i| !je_genericka(i))
    }
}

/// Expanze `%NAZEV%` proměnných prostředí v cestě.
fn expand_env(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut rest = path;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) => {
                let name = &after[..end];
                match std::env::var(name) {
                    Ok(val) => out.push_str(&val),
                    Err(_) => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// SAFETY: `hicon` je platná ikona; HBITMAPy z GetIconInfo uvolníme.
unsafe fn icon_to_rgba(hicon: HICON) -> Option<IconRgba> {
    let mut ii = ICONINFO::default();
    GetIconInfo(hicon, &mut ii).ok()?;

    // Rozměry z barevného bitmapu.
    let mut bmp = BITMAP::default();
    let got = GetObjectW(
        HGDIOBJ(ii.hbmColor.0),
        std::mem::size_of::<BITMAP>() as i32,
        Some(&mut bmp as *mut _ as *mut core::ffi::c_void),
    );
    if got == 0 {
        cleanup(&ii);
        return None;
    }
    let w = bmp.bmWidth.unsigned_abs();
    let h = bmp.bmHeight.unsigned_abs();
    if w == 0 || h == 0 || w > 512 || h > 512 {
        cleanup(&ii);
        return None;
    }

    // GetDIBits: top-down 32bit BGRA.
    let mut bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: -(h as i32), // záporné = top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut buf = vec![0u8; (w * h * 4) as usize];
    let dc = GetDC(Some(HWND::default()));
    let lines = GetDIBits(
        dc,
        ii.hbmColor,
        0,
        h,
        Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
        &mut bi,
        DIB_RGB_COLORS,
    );
    ReleaseDC(Some(HWND::default()), dc);
    cleanup(&ii);
    if lines == 0 {
        return None;
    }

    // BGRA → RGBA. Když je alfa všude nulová (staré ikony), zneprůhledni.
    let has_alpha = buf.chunks_exact(4).any(|px| px[3] != 0);
    for px in buf.chunks_exact_mut(4) {
        px.swap(0, 2); // B <-> R
        if !has_alpha {
            px[3] = 255;
        }
    }

    Some(IconRgba { w, h, rgba: buf })
}

/// SAFETY: uvolní HBITMAPy z ICONINFO.
unsafe fn cleanup(ii: &ICONINFO) {
    if !ii.hbmColor.is_invalid() {
        let _ = DeleteObject(HGDIOBJ(ii.hbmColor.0));
    }
    if !ii.hbmMask.is_invalid() {
        let _ = DeleteObject(HGDIOBJ(ii.hbmMask.0));
    }
}

// ── Generická ikona Windows ─────────────────────────────────────────
//
// Shell vrací pro .exe bez vlastní ikony (a služba v session 0 i pro
// leccos dalšího) obecné „okýnko“ Windows. Na seznamu procesů pak
// vypadá jako závada a hlavně zakryje lepší záložní zdroje. Pozná se
// porovnáním s tou samou ikonou, jak ji systém sám vydává — ne podle
// pevného otisku v kódu, ten by se rozešel s jinou verzí Windows.
//
// Porovnává se OTISK: průměry RGBA v mřížce 8×8. Je malý (256 B na
// velikost, v cache jich bývá pár), nezávislý na drobnostech
// převzorkování a dvě různé aplikace se v něm nesejdou.

/// Otisk ikony — průměrné RGBA v mřížce 8×8 políček.
pub type Otisk = [u8; 256];

/// Otisk obrázku. None = rozměry neodpovídají datům.
pub fn otisk(i: &IconRgba) -> Option<Otisk> {
    let (w, h) = (i.w as usize, i.h as usize);
    if w == 0 || h == 0 || i.rgba.len() < w * h * 4 {
        return None;
    }
    let mut out = [0u8; 256];
    for gy in 0..8 {
        let y0 = gy * h / 8;
        let y1 = ((gy + 1) * h / 8).max(y0 + 1).min(h);
        for gx in 0..8 {
            let x0 = gx * w / 8;
            let x1 = ((gx + 1) * w / 8).max(x0 + 1).min(w);
            let mut sum = [0u32; 4];
            let mut n = 0u32;
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = (y * w + x) * 4;
                    for (c, s) in sum.iter_mut().enumerate() {
                        *s += i.rgba[p + c] as u32;
                    }
                    n += 1;
                }
            }
            let o = (gy * 8 + gx) * 4;
            for c in 0..4 {
                out[o + c] = (sum[c] / n.max(1)) as u8;
            }
        }
    }
    Some(out)
}

/// Jsou si dva otisky tak blízko, že jde o tutéž ikonu? Tolerance
/// pokryje zaokrouhlení při jiném převzorkování; skutečně odlišná
/// ikona se liší o desítky v mnoha políčkách.
pub fn otisky_shodne(a: &Otisk, b: &Otisk) -> bool {
    let mut soucet = 0u32;
    let mut nejvic = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        let d = x.abs_diff(*y);
        soucet += d as u32;
        nejvic = nejvic.max(d);
    }
    soucet / 256 <= 3 && nejvic <= 48
}

/// Je to generická ikona aplikace Windows (žádná skutečná ikona)?
pub fn je_genericka(i: &IconRgba) -> bool {
    let Some(o) = otisk(i) else {
        return false;
    };
    genericke_otisky(i.w.max(i.h))
        .iter()
        .any(|g| otisky_shodne(&o, g))
}

/// Otisky generických ikon v dané velikosti — cache pro pár velikostí
/// (32 ze služby, 48 ze shellu v UI). Malá a trvalá: drží jen otisky.
fn genericke_otisky(hrana: u32) -> Vec<Otisk> {
    use std::sync::{Mutex, OnceLock};
    /// (hrana, otisky generických ikon v té velikosti)
    type Cache = Mutex<Vec<(u32, Vec<Otisk>)>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(Vec::new()));
    if let Ok(c) = cache.lock() {
        if let Some((_, v)) = c.iter().find(|(h, _)| *h == hrana) {
            return v.clone();
        }
    }
    let v: Vec<Otisk> = genericke_ikony(hrana).iter().filter_map(otisk).collect();
    if let Ok(mut c) = cache.lock() {
        // Velikostí je v praxi pár; pojistka proti růstu bez konce.
        if c.len() >= 8 {
            c.remove(0);
        }
        c.push((hrana, v.clone()));
    }
    v
}

/// Generické ikony, jak je vydává systém: „aplikace bez ikony“
/// (SIID_APPLICATION — tu shell dává .exe bez vlastní ikony) a výchozí
/// ikona okna (IDI_APPLICATION — tu mají okna bez ikony).
pub(crate) fn genericke_ikony(hrana: u32) -> Vec<IconRgba> {
    use windows::Win32::UI::Shell::{
        SHDefExtractIconW, SHGetStockIconInfo, SHGSI_ICONLOCATION, SHSTOCKICONINFO,
        SIID_APPLICATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        LoadImageW, IDI_APPLICATION, IMAGE_ICON, LR_SHARED,
    };
    let hrana = hrana.clamp(16, 256);
    let mut out = Vec::new();
    // SAFETY: SHSTOCKICONINFO má nastavenou velikost; HICON ze
    // SHDefExtractIcon uvolníme, sdílený HICON z LoadImage (LR_SHARED)
    // se uvolňovat nesmí.
    unsafe {
        let mut info = SHSTOCKICONINFO {
            cbSize: std::mem::size_of::<SHSTOCKICONINFO>() as u32,
            ..Default::default()
        };
        if SHGetStockIconInfo(SIID_APPLICATION, SHGSI_ICONLOCATION, &mut info).is_ok() {
            let mut hicon = HICON::default();
            let hr = SHDefExtractIconW(
                PCWSTR(info.szPath.as_ptr()),
                info.iIcon,
                0,
                Some(&mut hicon),
                None,
                hrana,
            );
            if hr.is_ok() && !hicon.is_invalid() {
                if let Some(i) = icon_to_rgba(hicon) {
                    out.push(i);
                }
                let _ = DestroyIcon(hicon);
            }
        }
        if let Ok(h) = LoadImageW(
            None,
            IDI_APPLICATION,
            IMAGE_ICON,
            hrana as i32,
            hrana as i32,
            LR_SHARED,
        ) {
            if let Some(i) = icon_to_rgba(HICON(h.0)) {
                out.push(i);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plna(w: u32, h: u32, px: [u8; 4]) -> IconRgba {
        IconRgba {
            w,
            h,
            rgba: px
                .iter()
                .copied()
                .cycle()
                .take((w * h * 4) as usize)
                .collect(),
        }
    }

    #[test]
    fn otisk_plne_barvy_je_ta_barva() {
        let o = otisk(&plna(32, 32, [10, 20, 30, 255])).unwrap();
        assert!(o.chunks_exact(4).all(|c| c == [10, 20, 30, 255]));
        // Nesedící délka dat = žádný otisk, ne panika.
        let vadna = IconRgba {
            w: 4,
            h: 4,
            rgba: vec![0; 3],
        };
        assert!(otisk(&vadna).is_none());
    }

    #[test]
    fn shoda_otisku_snese_sum_ale_ne_jinou_ikonu() {
        let a = otisk(&plna(32, 32, [100, 100, 100, 255])).unwrap();
        let b = otisk(&plna(48, 48, [101, 99, 100, 255])).unwrap();
        let c = otisk(&plna(32, 32, [200, 40, 40, 255])).unwrap();
        assert!(otisky_shodne(&a, &a));
        assert!(otisky_shodne(&a, &b));
        assert!(!otisky_shodne(&a, &c));
    }

    #[test]
    fn genericka_ikona_se_pozna_a_skutecna_ne() {
        // Samotná generická ikona systému se musí poznat v obou
        // velikostech, ve kterých ikony chodí (služba 32, shell UI 48).
        for hrana in [32, 48] {
            let g = genericke_ikony(hrana);
            assert!(!g.is_empty(), "systém nevydal generickou ikonu {hrana}");
            assert!(g.iter().all(je_genericka));
        }
        // Skutečná ikona (Průzkumník) generická není.
        let windir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let explorer = extract_pe(&format!(r"{windir}\explorer.exe")).expect("ikona Průzkumníka");
        assert!(!je_genericka(&explorer));
        // Plná barva taky ne.
        assert!(!je_genericka(&plna(32, 32, [200, 40, 40, 255])));
    }

    #[test]
    fn exe_bez_ikony_nevraci_genericke_okynko() {
        // Shell by pro .exe bez ikony vrátil „okýnko“; extract() ho musí
        // zahodit. Hledá se systémové .exe, které ikonu v resource nemá.
        let windir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let kandidati = [
            "svchost.exe",
            "smss.exe",
            "csrss.exe",
            "wininit.exe",
            "lsass.exe",
        ];
        let Some(bez) = kandidati
            .iter()
            .map(|n| format!(r"{windir}\System32\{n}"))
            .find(|p| std::path::Path::new(p).is_file() && extract_pe(p).is_none())
        else {
            return; // na tomhle systému mají všechny ikonu — nic k ověření
        };
        if let Some(raw) = extract_raw(&bez) {
            assert!(
                je_genericka(&raw),
                "shell vrátil pro {bez} něco jiného než okýnko"
            );
        }
        assert!(extract(&bez).is_none());
    }
}
