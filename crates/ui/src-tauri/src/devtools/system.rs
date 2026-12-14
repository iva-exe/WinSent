//! Dev tools → Systémové knihovny: běhová prostředí a knihovny, na
//! kterých stojí programy a hry — Visual C++, .NET, DirectX, Vulkan,
//! XAudio/XInput, OpenAL, PhysX, WebView2.
//!
//! Jen čtení a nic se nespouští: verze z registru (seznam odinstalací,
//! klíče VC runtime a .NET Framework) a z VERSIONINFO knihoven
//! v System32 a SysWOW64. 64bitový proces čte SysWOW64 přímo (žádné
//! přesměrování souborového systému), takže se ukážou obě architektury.
//! Výsledek drží cache do vynuceného obnovení.

use super::*;

// ─────────────────────────────── DTO ───────────────────────────────

/// Odpověď `query_dev_system_libs`.
#[derive(Debug, Clone, Serialize)]
pub struct SystemoveDto {
    pub categories: Vec<SysKategorie>,
    /// Nativní architektura systému (x64 | arm64 | x86).
    pub native_arch: &'static str,
    pub scanned_ts: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SysKategorie {
    /// cpp | dotnet | grafika | zvuk | ostatni
    pub id: &'static str,
    pub name: &'static str,
    /// Česky, srozumitelně: k čemu to je a kdy na tom záleží.
    pub about: &'static str,
    pub items: Vec<SysPolozka>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SysPolozka {
    pub name: String,
    pub about: Option<String>,
    /// Po architekturách / verzích. Prázdné = v systému není.
    pub entries: Vec<SysZaznam>,
    /// Odkud údaj je: "registr", "soubor".
    pub source: &'static str,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SysZaznam {
    /// x64 | x86 | arm64; None = nezávislé na architektuře.
    pub arch: Option<&'static str>,
    pub version: Option<String>,
    pub note: Option<String>,
}

fn zaznam(arch: Option<&'static str>, version: Option<String>, note: Option<String>) -> SysZaznam {
    SysZaznam {
        arch,
        version,
        note,
    }
}

// ─────────────────────────────── zdroje ───────────────────────────────

/// Verze souboru z VS_FIXEDFILEINFO („10.0.19041.3636“).
fn verze_souboru(p: &Path) -> Option<String> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO,
    };
    let w = HSTRING::from(p.to_string_lossy().as_ref());
    // SAFETY: buffer vlastníme a žije po celé čtení; VerQueryValueW
    // vrací ukazatel DOVNITŘ něj a délka se ověří proti struktuře.
    unsafe {
        let size = GetFileVersionInfoSizeW(&w, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&w, None, size, data.as_mut_ptr() as *mut _).ok()?;
        let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        if !VerQueryValueW(
            data.as_ptr() as *const _,
            &HSTRING::from("\\"),
            &mut ptr,
            &mut len,
        )
        .as_bool()
            || ptr.is_null()
            || (len as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }
        let f = &*(ptr as *const VS_FIXEDFILEINFO);
        if f.dwSignature != 0xFEEF_04BD {
            return None;
        }
        let (mut a, mut b) = (f.dwFileVersionMS >> 16, f.dwFileVersionMS & 0xffff);
        let (c, d) = (f.dwFileVersionLS >> 16, f.dwFileVersionLS & 0xffff);
        normalizuj_nt(&mut a, &mut b, c);
        Some(format!("{a}.{b}.{c}.{d}"))
    }
}

/// Proces bez manifestu „supportedOS Windows 10“ dostává od version.dll
/// u systémových souborů verzi 6.2 místo 10.0 (kompatibilní lež
/// Windows 8). Číslo sestavení je ale pravé a Windows 10/11 začínají
/// sestavením 10240 — takové „6.2/6.3“ je ve skutečnosti 10.0.
fn normalizuj_nt(a: &mut u32, b: &mut u32, sestaveni: u32) {
    if *a == 6 && (*b == 2 || *b == 3) && sestaveni >= 10240 {
        *a = 10;
        *b = 0;
    }
}

/// Záznam seznamu odinstalací.
struct Odinstalace {
    nazev: String,
    verze: Option<String>,
    systemova: bool,
}

fn nacti_odinstalace() -> Vec<Odinstalace> {
    let vetve: [(RegKey, &str); 3] = [
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            HKEY_CURRENT_USER,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
    ];
    let mut out = Vec::new();
    for (root, klic) in vetve {
        for sub in registry::enum_subkeys(root, klic) {
            let k = format!(r"{klic}\{sub}");
            let Some(nazev) = registry::read_string(root, &k, "DisplayName") else {
                continue;
            };
            out.push(Odinstalace {
                nazev: nazev.trim().to_string(),
                verze: registry::read_string(root, &k, "DisplayVersion"),
                systemova: registry::read_u64(root, &k, "SystemComponent") == Some(1),
            });
        }
    }
    out
}

/// „Microsoft Visual C++ 2015-2022 Redistributable (x64) - 14.40.33810“
/// → („2015–2022“, "x64"). Bez architektury v názvu je to x86 (2005).
fn parse_vc_redist(nazev: &str) -> Option<(String, &'static str)> {
    let zbytek = nazev.strip_prefix("Microsoft Visual C++ ")?;
    let n = nazev.to_lowercase();
    if !n.contains("redistributable") {
        return None;
    }
    let rok = zbytek.split_whitespace().next()?;
    // Od 14.50 (VS 2026) se balík jmenuje „Visual C++ v14 Redistributable“
    // a ročník v názvu nemá — pořád je to tentýž runtime 14.x od 2015.
    let rok = if rok.eq_ignore_ascii_case("v14") {
        "2015-2026 (v14)"
    } else if rok.starts_with("20") {
        rok
    } else {
        return None;
    };
    let arch = if n.contains("arm64") {
        "arm64"
    } else if n.contains("x64") || n.contains("amd64") {
        "x64"
    } else if n.contains("ia64") {
        return None;
    } else {
        "x86"
    };
    Some((rok.replace('-', "–"), arch))
}

/// Hodnota `Release` z NDP\v4\Full → verze .NET Frameworku (tabulka
/// z dokumentace Microsoftu „Determine which .NET Framework versions
/// are installed“; prahy jsou minimální hodnoty dané verze).
fn net_framework(release: u64) -> &'static str {
    const T: &[(u64, &str)] = &[
        (533_320, "4.8.1"),
        (528_040, "4.8"),
        (461_808, "4.7.2"),
        (461_308, "4.7.1"),
        (460_798, "4.7"),
        (394_802, "4.6.2"),
        (394_254, "4.6.1"),
        (393_295, "4.6"),
        (379_893, "4.5.2"),
        (378_675, "4.5.1"),
        (378_389, "4.5"),
    ];
    T.iter()
        .find(|(min, _)| release >= *min)
        .map(|(_, v)| *v)
        .unwrap_or("4.0")
}

/// Složky systémových knihoven s architekturou a výpisem jmen (jedno
/// čtení složky místo stovek dotazů „existuje?“).
struct SysSlozka {
    arch: &'static str,
    cesta: PathBuf,
    jmena: HashSet<String>,
}

fn sys_slozky(native: &'static str) -> Vec<SysSlozka> {
    let win = proc_env("SystemRoot");
    let mut v = vec![(native, win.join("System32"))];
    let wow = win.join("SysWOW64");
    if wow.is_dir() {
        v.push(("x86", wow));
    }
    v.into_iter()
        .map(|(arch, cesta)| SysSlozka {
            arch,
            jmena: std::fs::read_dir(&cesta)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().to_lowercase())
                .collect(),
            cesta,
        })
        .collect()
}

fn nativni_arch() -> &'static str {
    let a = registry::read_string(HKEY_LOCAL_MACHINE, KLIC_SYS_ENV, "PROCESSOR_ARCHITECTURE")
        .or_else(|| std::env::var("PROCESSOR_ARCHITEW6432").ok())
        .or_else(|| std::env::var("PROCESSOR_ARCHITECTURE").ok())
        .unwrap_or_default()
        .to_ascii_uppercase();
    match a.as_str() {
        "ARM64" => "arm64",
        "X86" => "x86",
        _ => "x64",
    }
}

/// Knihovna v System32/SysWOW64: verze po architekturách.
fn dll(slozky: &[SysSlozka], nazev: &str, soubor: &str, about: Option<&str>) -> SysPolozka {
    let s = soubor.to_lowercase();
    SysPolozka {
        name: nazev.to_string(),
        about: about.map(str::to_string),
        entries: slozky
            .iter()
            .filter(|d| d.jmena.contains(&s))
            .map(|d| zaznam(Some(d.arch), verze_souboru(&d.cesta.join(soubor)), None))
            .collect(),
        source: "soubor",
    }
}

/// Sada starých knihoven (d3dx9_24…43): kolik z nich je, po architekturách,
/// a verze té nejnovější.
fn sada(slozky: &[SysSlozka], nazev: &str, soubory: &[String], about: &str) -> SysPolozka {
    let entries = slozky
        .iter()
        .filter_map(|d| {
            let ma: Vec<&String> = soubory
                .iter()
                .filter(|f| d.jmena.contains(f.as_str()))
                .collect();
            let posledni = ma.last()?;
            Some(zaznam(
                Some(d.arch),
                verze_souboru(&d.cesta.join(posledni.as_str())),
                Some(format!(
                    "{} z {} souborů, nejnovější {}",
                    ma.len(),
                    soubory.len(),
                    posledni
                )),
            ))
        })
        .collect();
    SysPolozka {
        name: nazev.to_string(),
        about: Some(about.to_string()),
        entries,
        source: "soubor",
    }
}

fn rada(pre: &str, od: u32, do_: u32) -> Vec<String> {
    (od..=do_).map(|i| format!("{pre}{i}.dll")).collect()
}

/// Verze .NET (Core) z `dotnet\shared\<framework>\<verze>` — instalátor
/// je tam zakládá a dotnet sám je čte odsud.
fn dotnet_shared(pf: &Path, fw: &str) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(pf.join(r"dotnet\shared").join(fw))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with(|c: char| c.is_ascii_digit()))
        .collect();
    v.sort_by(|a, b| porovnej(b, a));
    v
}

fn z_odinstalaci(odin: &[Odinstalace], nazev: &str, hledej: &[&str], about: &str) -> SysPolozka {
    let mut entries: Vec<SysZaznam> = Vec::new();
    for o in odin.iter().filter(|o| {
        let n = o.nazev.to_lowercase();
        hledej.iter().any(|h| n.contains(h))
    }) {
        let z = zaznam(None, o.verze.clone(), Some(o.nazev.clone()));
        if !entries.contains(&z) {
            entries.push(z);
        }
    }
    SysPolozka {
        name: nazev.to_string(),
        about: Some(about.to_string()),
        entries,
        source: "registr",
    }
}

// ─────────────────────────────── kategorie ───────────────────────────────

fn c_runtime(odin: &[Odinstalace], slozky: &[SysSlozka], native: &'static str) -> SysKategorie {
    let mut roky: Vec<(String, Vec<SysZaznam>)> = Vec::new();
    for o in odin.iter().filter(|o| !o.systemova) {
        let Some((rok, arch)) = parse_vc_redist(&o.nazev) else {
            continue;
        };
        let z = zaznam(Some(arch), o.verze.clone(), None);
        match roky.iter_mut().find(|(r, _)| *r == rok) {
            Some((_, v)) => {
                if !v.contains(&z) {
                    v.push(z);
                }
            }
            None => roky.push((rok, vec![z])),
        }
    }
    // Nejnovější ročník nahoru.
    roky.sort_by(|a, b| b.0.cmp(&a.0));
    let mut items: Vec<SysPolozka> = roky
        .into_iter()
        .map(|(rok, mut entries)| {
            entries.sort_by_key(|e| e.arch);
            SysPolozka {
                name: format!("Visual C++ {rok} Redistributable"),
                about: None,
                entries,
                source: "registr",
            }
        })
        .collect();
    // Klíč, podle kterého instalátory her poznávají, že 14.x už je.
    let mut vc14 = Vec::new();
    for (root_klic, arch) in [
        (
            format!(r"SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\{native}"),
            native,
        ),
        (
            r"SOFTWARE\WOW6432Node\Microsoft\VisualStudio\14.0\VC\Runtimes\x86".to_string(),
            "x86",
        ),
    ] {
        if registry::read_u64(HKEY_LOCAL_MACHINE, &root_klic, "Installed") == Some(1) {
            let v = registry::read_string(HKEY_LOCAL_MACHINE, &root_klic, "Version")
                .map(|v| v.trim_start_matches('v').to_string());
            vc14.push(zaznam(Some(arch), v, None));
        }
    }
    items.push(SysPolozka {
        name: "VC++ 14 runtime (klíč VC\\Runtimes)".into(),
        about: Some(
            "Podle tohohle klíče instalátory poznají, že runtime 2015–2022 už v systému je.".into(),
        ),
        entries: vc14,
        source: "registr",
    });
    for (n, f, a) in [
        (
            "vcruntime140.dll",
            "vcruntime140.dll",
            Some("Jádro runtime Visual C++ 2015–2022."),
        ),
        (
            "vcruntime140_1.dll",
            "vcruntime140_1.dll",
            Some("Doplněk pro 64bitové programy (výjimky)."),
        ),
        (
            "msvcp140.dll",
            "msvcp140.dll",
            Some("Standardní knihovna C++ (2015–2022)."),
        ),
        (
            "ucrtbase.dll",
            "ucrtbase.dll",
            Some("Univerzální C runtime — součást Windows."),
        ),
        ("msvcr120.dll (2013)", "msvcr120.dll", None),
        ("msvcr110.dll (2012)", "msvcr110.dll", None),
        ("msvcr100.dll (2010)", "msvcr100.dll", None),
    ] {
        items.push(dll(slozky, n, f, a));
    }
    SysKategorie {
        id: "cpp",
        name: "C/C++ runtime",
        about: "Knihovny Visual C++, bez kterých se většina programů a her nespustí (hláška „chybí VCRUNTIME140.dll“). Každý ročník se instaluje zvlášť a 32bitové programy potřebují verzi x86 i na 64bitových Windows.",
        items,
    }
}

fn dotnet(native: &'static str) -> SysKategorie {
    let mut items = Vec::new();
    let ndp = r"SOFTWARE\Microsoft\NET Framework Setup\NDP";
    let fw4 =
        registry::read_u64(HKEY_LOCAL_MACHINE, &format!(r"{ndp}\v4\Full"), "Release").map(|r| {
            zaznam(
                None,
                Some(net_framework(r).to_string()),
                Some(format!(
                    "Release {r}{}",
                    registry::read_string(
                        HKEY_LOCAL_MACHINE,
                        &format!(r"{ndp}\v4\Full"),
                        "Version"
                    )
                    .map(|v| format!(" · {v}"))
                    .unwrap_or_default()
                )),
            )
        });
    items.push(SysPolozka {
        name: ".NET Framework 4.x".into(),
        about: Some("Součást Windows; starší desktopové programy (WinForms, WPF).".into()),
        entries: fw4.into_iter().collect(),
        source: "registr",
    });
    let fw35 = (registry::read_u64(HKEY_LOCAL_MACHINE, &format!(r"{ndp}\v3.5"), "Install")
        == Some(1))
    .then(|| {
        zaznam(
            None,
            registry::read_string(HKEY_LOCAL_MACHINE, &format!(r"{ndp}\v3.5"), "Version"),
            registry::read_u64(HKEY_LOCAL_MACHINE, &format!(r"{ndp}\v3.5"), "SP")
                .map(|s| format!("SP{s}")),
        )
    });
    items.push(SysPolozka {
        name: ".NET Framework 3.5 (včetně 2.0)".into(),
        about: Some("Volitelná součást Windows; chtějí ji hlavně staré hry a nástroje.".into()),
        entries: fw35.into_iter().collect(),
        source: "registr",
    });
    let pf = proc_env("ProgramFiles");
    let pf86 = proc_env("ProgramFiles(x86)");
    for (fw, nazev, about) in [
        (
            "Microsoft.NETCore.App",
            ".NET Runtime",
            "Moderní .NET (5 a novější) pro konzolové a serverové programy.",
        ),
        (
            "Microsoft.WindowsDesktop.App",
            ".NET Desktop Runtime",
            "Moderní .NET pro okenní programy (WinForms, WPF).",
        ),
        (
            "Microsoft.AspNetCore.App",
            "ASP.NET Core Runtime",
            "Webové servery a služby v .NET.",
        ),
    ] {
        let mut entries: Vec<SysZaznam> = dotnet_shared(&pf, fw)
            .into_iter()
            .map(|v| zaznam(Some(native), Some(v), None))
            .collect();
        if pf86 != pf && !pf86.as_os_str().is_empty() {
            entries.extend(
                dotnet_shared(&pf86, fw)
                    .into_iter()
                    .map(|v| zaznam(Some("x86"), Some(v), None)),
            );
        }
        items.push(SysPolozka {
            name: nazev.into(),
            about: Some(about.into()),
            entries,
            source: "soubor",
        });
    }
    SysKategorie {
        id: "dotnet",
        name: ".NET",
        about: "Běhová prostředí pro programy napsané v C# a dalších jazycích .NET. Starý .NET Framework je součást Windows; moderní .NET (6, 8, 9…) se instaluje zvlášť a každá hlavní verze vedle ostatních.",
        items,
    }
}

fn grafika(slozky: &[SysSlozka]) -> SysKategorie {
    let mut items = vec![
        dll(
            slozky,
            "Direct3D 12",
            "d3d12.dll",
            Some("Moderní hry; části D3D12 se aktualizují s Windows."),
        ),
        dll(slozky, "Direct3D 12 Core", "d3d12core.dll", None),
        dll(slozky, "Direct3D 11", "d3d11.dll", None),
        dll(slozky, "Direct3D 9", "d3d9.dll", None),
        dll(
            slozky,
            "DXGI",
            "dxgi.dll",
            Some("Společná vrstva Direct3D pro výstup na obrazovku."),
        ),
        dll(slozky, "D3DCompiler 47", "d3dcompiler_47.dll", None),
    ];
    items.push(sada(
        slozky,
        "D3DX9 (DirectX 9, 2004–2010)",
        &rada("d3dx9_", 24, 43),
        "Doplňky ze starého „DirectX End-User Runtime“ (červen 2010). Hry z let 2004–2012 je chtějí; Windows je samy nemají.",
    ));
    items.push(sada(
        slozky,
        "D3DX10",
        &rada("d3dx10_", 33, 43),
        "Totéž pro hry s DirectX 10.",
    ));
    items.push(sada(
        slozky,
        "D3DX11",
        &rada("d3dx11_", 42, 43),
        "Totéž pro rané hry s DirectX 11.",
    ));
    items.push(sada(
        slozky,
        "D3DCompiler (staré)",
        &rada("d3dcompiler_", 33, 43),
        "Překladač shaderů ze starého DirectX SDK.",
    ));
    items.push(dll(
        slozky,
        "Vulkan (vulkan-1.dll)",
        "vulkan-1.dll",
        Some("Instaluje ho ovladač grafiky; hry na Vulkanu (Doom, emulátory, DXVK)."),
    ));
    items.push(dll(
        slozky,
        "OpenGL (opengl32.dll)",
        "opengl32.dll",
        Some("Vstupní knihovna Windows; skutečné OpenGL dodává ovladač."),
    ));
    SysKategorie {
        id: "grafika",
        name: "Grafika",
        about: "DirectX, Vulkan a OpenGL — přes ně hry a grafické programy kreslí na grafickou kartu. Moderní části jsou součástí Windows a ovladače; staré doplňky D3DX se doinstalovávají pro starší hry.",
        items,
    }
}

fn zvuk(slozky: &[SysSlozka], odin: &[Odinstalace]) -> SysKategorie {
    let mut items = vec![
        dll(
            slozky,
            "XAudio 2.9",
            "xaudio2_9.dll",
            Some("Zvuk moderních her; součást Windows 10/11."),
        ),
        dll(slozky, "XAudio 2.8", "xaudio2_8.dll", None),
        sada(
            slozky,
            "XAudio 2.0–2.7 (staré)",
            &rada("xaudio2_", 0, 7),
            "Ze starého DirectX runtime; bez nich staré hry nemají zvuk nebo spadnou.",
        ),
        sada(
            slozky,
            "X3DAudio (staré)",
            &rada("x3daudio1_", 0, 7),
            "Prostorový zvuk ze starého DirectX.",
        ),
        dll(
            slozky,
            "XInput 1.4",
            "xinput1_4.dll",
            Some("Ovladače (gamepady Xbox); součást Windows."),
        ),
        dll(
            slozky,
            "XInput 1.3",
            "xinput1_3.dll",
            Some("Starší verze ze starého DirectX runtime — chce ji řada starších her."),
        ),
        dll(slozky, "XInput 9.1.0", "xinput9_1_0.dll", None),
        dll(
            slozky,
            "GameInput",
            "gameinput.dll",
            Some("Novější vstupní rozhraní Microsoftu pro hry."),
        ),
        dll(
            slozky,
            "OpenAL (OpenAL32.dll)",
            "openal32.dll",
            Some("Prostorový zvuk některých her; instaluje se zvlášť (oalinst)."),
        ),
        dll(
            slozky,
            "OpenAL wrapper (wrap_oal.dll)",
            "wrap_oal.dll",
            None,
        ),
    ];
    let oal = z_odinstalaci(
        odin,
        "OpenAL (instalace)",
        &["openal"],
        "Záznam instalátoru OpenAL v seznamu programů.",
    );
    if !oal.entries.is_empty() {
        items.push(oal);
    }
    SysKategorie {
        id: "zvuk",
        name: "Zvuk a vstup",
        about: "Knihovny pro zvuk her (XAudio, OpenAL) a ovládání gamepadem (XInput). Nové verze jsou ve Windows; ty staré přidává DirectX End-User Runtime nebo instalátor hry.",
        items,
    }
}

fn ostatni(slozky: &[SysSlozka], odin: &[Odinstalace]) -> SysKategorie {
    let wv_guid = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
    let wv: Vec<SysZaznam> = [
        (
            HKEY_LOCAL_MACHINE,
            format!(r"SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{wv_guid}"),
            "pro všechny",
        ),
        (
            HKEY_LOCAL_MACHINE,
            format!(r"SOFTWARE\Microsoft\EdgeUpdate\Clients\{wv_guid}"),
            "pro všechny",
        ),
        (
            HKEY_CURRENT_USER,
            format!(r"SOFTWARE\Microsoft\EdgeUpdate\Clients\{wv_guid}"),
            "jen pro uživatele",
        ),
    ]
    .iter()
    .filter_map(|(root, k, kdo)| {
        let v = registry::read_string(*root, k, "pv")?;
        (v != "0.0.0.0" && !v.is_empty())
            .then(|| zaznam(None, Some(v), Some(format!("instalace {kdo}"))))
    })
    .fold(Vec::new(), |mut acc, z| {
        if !acc.iter().any(|a: &SysZaznam| a.version == z.version) {
            acc.push(z);
        }
        acc
    });
    let mut items = vec![SysPolozka {
        name: "WebView2 Runtime".into(),
        about: Some(
            "Vestavěný Edge, kterým se kreslí okna mnoha aplikací (Teams, Widgety, i WinSent)."
                .into(),
        ),
        entries: wv,
        source: "registr",
    }];
    items.push(z_odinstalaci(
        odin,
        "NVIDIA PhysX",
        &["physx"],
        "Fyzika ve hrách (hlavně 2008–2015); instaluje se s ovladačem NVIDIA nebo hrou.",
    ));
    items.push(dll(
        slozky,
        "PhysX loader (PhysXLoader.dll)",
        "physxloader.dll",
        None,
    ));
    let xna = z_odinstalaci(
        odin,
        "XNA Framework",
        &["xna framework"],
        "Hry postavené na XNA (Terraria, Stardew Valley ve starších verzích).",
    );
    if !xna.entries.is_empty() {
        items.push(xna);
    }
    items.push(dll(
        slozky,
        "MSXML 6",
        "msxml6.dll",
        Some("Čtení XML pro starší programy; součást Windows."),
    ));
    items.push(dll(
        slozky,
        "Media Foundation (mfplat.dll)",
        "mfplat.dll",
        Some("Přehrávání videa ve hrách a aplikacích. Edice Windows „N“ ji nemají bez Media Feature Packu."),
    ));
    items.push(dll(
        slozky,
        "Visual Basic 6 runtime",
        "msvbvm60.dll",
        Some("Velmi staré programy napsané ve VB6."),
    ));
    SysKategorie {
        id: "ostatni",
        name: "Ostatní",
        about: "Další běhová prostředí, na která programy a hry spoléhají: WebView2 pro okna aplikací, PhysX pro fyziku ve hrách, přehrávání videa a staré runtime knihovny.",
        items,
    }
}

fn zjisti() -> SystemoveDto {
    let native = nativni_arch();
    let odin = nacti_odinstalace();
    let slozky = sys_slozky(native);
    SystemoveDto {
        categories: vec![
            c_runtime(&odin, &slozky, native),
            dotnet(native),
            grafika(&slozky),
            zvuk(&slozky, &odin),
            ostatni(&slozky, &odin),
        ],
        native_arch: native,
        scanned_ts: ted(),
    }
}

static CACHE_S: Mutex<Option<SystemoveDto>> = Mutex::new(None);
static ZJISTOVANI_BEZI: Mutex<()> = Mutex::new(());

fn systemove(force: bool) -> SystemoveDto {
    let _g = ZJISTOVANI_BEZI.lock().unwrap_or_else(|e| e.into_inner());
    if !force {
        if let Some(d) = CACHE_S.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            return d;
        }
    }
    let d = zjisti();
    *CACHE_S.lock().unwrap_or_else(|e| e.into_inner()) = Some(d.clone());
    d
}

// ─────────────────────────── Tauri příkazy ───────────────────────────

/// Systémové knihovny po kategoriích (registr + verze souborů).
#[tauri::command]
pub async fn query_dev_system_libs(force: Option<bool>) -> Result<SystemoveDto, String> {
    let force = force.unwrap_or(false);
    crate::v_poolu(move || systemove(force)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vc_redist_nazvy() {
        assert_eq!(
            parse_vc_redist("Microsoft Visual C++ 2015-2022 Redistributable (x64) - 14.40.33810"),
            Some(("2015–2022".into(), "x64"))
        );
        assert_eq!(
            parse_vc_redist("Microsoft Visual C++ 2010  x86 Redistributable - 10.0.40219"),
            Some(("2010".into(), "x86"))
        );
        assert_eq!(
            parse_vc_redist("Microsoft Visual C++ 2008 Redistributable - x64 9.0.30729.6161"),
            Some(("2008".into(), "x64"))
        );
        assert_eq!(
            parse_vc_redist("Microsoft Visual C++ 2005 Redistributable"),
            Some(("2005".into(), "x86"))
        );
        assert_eq!(
            parse_vc_redist("Microsoft Visual C++ v14 Redistributable (x86) - 14.51.36247"),
            Some(("2015–2026 (v14)".into(), "x86"))
        );
        assert_eq!(
            parse_vc_redist("Microsoft Visual C++ 2022 Arm64 Redistributable - 14.40"),
            Some(("2022".into(), "arm64"))
        );
        // Součásti MSI (Minimum/Additional Runtime) nejsou redistributable.
        assert_eq!(
            parse_vc_redist("Microsoft Visual C++ 2022 X64 Minimum Runtime - 14.40.33810"),
            None
        );
        assert_eq!(parse_vc_redist("Visual Studio Build Tools 2022"), None);
    }

    #[test]
    fn net_framework_release() {
        assert_eq!(net_framework(533_325), "4.8.1");
        assert_eq!(net_framework(528_372), "4.8");
        assert_eq!(net_framework(461_814), "4.7.2");
        assert_eq!(net_framework(394_806), "4.6.2");
        assert_eq!(net_framework(378_389), "4.5");
        assert_eq!(net_framework(1), "4.0");
    }

    #[test]
    fn verze_systemove_knihovny() {
        let k = proc_env("SystemRoot").join(r"System32\kernel32.dll");
        let v = verze_souboru(&k).expect("kernel32 má VERSIONINFO");
        assert!(v.starts_with("10.0."), "{v}");
        assert_eq!(verze_souboru(Path::new(r"C:\neexistuje\nic.dll")), None);
    }

    /// `cargo test -p ui -- --ignored systemove_naostro --nocapture`
    #[test]
    #[ignore]
    fn systemove_naostro() {
        let t = Instant::now();
        let d = systemove(true);
        println!(
            "systémové knihovny: {} ms, nativní {}",
            t.elapsed().as_millis(),
            d.native_arch
        );
        for k in &d.categories {
            println!("[{}]", k.name);
            for i in &k.items {
                let e: Vec<String> = i
                    .entries
                    .iter()
                    .map(|e| {
                        format!(
                            "{}{}{}",
                            e.arch.map(|a| format!("{a} ")).unwrap_or_default(),
                            e.version.clone().unwrap_or_else(|| "?".into()),
                            e.note
                                .as_ref()
                                .map(|n| format!(" ({n})"))
                                .unwrap_or_default()
                        )
                    })
                    .collect();
                println!(
                    "  {:<40} {}",
                    i.name,
                    if e.is_empty() {
                        "—".into()
                    } else {
                        e.join(" | ")
                    }
                );
            }
        }
    }
}
