//! Spuštění nainstalovaného instalátoru z UI: oprava služby (`/repair`)
//! a aktualizace (`/quiet`). Vždycky jen kopie v Program Files, kam bez
//! práv správce nikdo nezapíše.
//!
//! K opravě:
//!
//! Služba se může ocitnout v klidu i bez pádu — stačí ruční „stop"
//! ve Správci služeb nebo přerušená aktualizace. Automatické akce
//! po pádu (`sc failure`) se na takové zastavení **nevztahují**:
//! Windows je považují za záměr správce a samy nic nespouští. Bez
//! zásahu tak aplikace mlčí a jediné, co uživatel vidí, je „služba
//! neběží".
//!
//! UI běží pod běžným uživatelem (SPEC 2.1) a na správu služeb
//! nedosáhne. Nesahá proto na SCM samo — pustí instalátor, který si
//! o práva správce řekne svým manifestem a Windows zobrazí obvyklou
//! výzvu. S přepínačem `/repair` instalátor jen srovná registraci
//! služby a (re)startuje ji z nainstalovaných souborů — bez sítě.
//! Dřív se pouštěl bez parametrů, tedy jako instalace, a ta se jako
//! první ptá GitHubu: offline nebo s vyčerpaným limitem API skončila
//! chybou dřív, než by službu vůbec zkusila nastartovat. Pro stažení
//! chybějících souborů instalátor síť použije sám.
//!
//! Starší `WinsentSetup.exe`, který `/repair` nezná, přepínač přeskočí
//! a zachová se jako dřív.
//!
//! Držíme tím linii celé aplikace: my ukážeme problém a cestu ven,
//! spoušť mačká uživatel.

use windows::core::HSTRING;
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// Chyby opravy.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("instalátor jsem nenašel ({0}) — spusť WinsentSetup.exe ručně")]
    NotFound(String),
    #[error("k tomuhle je potřeba souhlas správce a ten nepřišel")]
    Odmitnuto,
    #[error("instalátor se nepodařilo spustit: {0}")]
    Spawn(String),
}

/// Kopie instalátoru, kterou si sám položil vedle aplikace.
fn setup_path() -> std::path::PathBuf {
    crate::install_dir().join("WinsentSetup.exe")
}

/// Pustí instalátor s `prepinac` a hned se vrátí. Na výsledek se nečeká:
/// po opravě se ukazatel v hlavičce rozsvítí při nejbližším pollu, při
/// aktualizaci instalátor tohle okno zavře a pustí nové.
///
/// Přes `ShellExecuteExW`, ne `CreateProcess`: jen ten respektuje
/// manifest s požadavkem na práva správce, takže výzvu UAC zobrazí
/// Windows samy a v obvyklé podobě.
pub fn launch(prepinac: &str) -> Result<(), Error> {
    let exe = setup_path();
    if !exe.is_file() {
        return Err(Error::NotFound(exe.display().to_string()));
    }
    let wexe = HSTRING::from(exe.to_string_lossy().as_ref());
    let wargs = HSTRING::from(prepinac);
    let wdir = exe
        .parent()
        .map(|p| HSTRING::from(p.to_string_lossy().as_ref()));

    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        // NOASYNC → volání dokončí práci dřív, než se vrátí.
        fMask: SEE_MASK_NOASYNC,
        lpFile: windows::core::PCWSTR(wexe.as_ptr()),
        lpParameters: windows::core::PCWSTR(wargs.as_ptr()),
        lpDirectory: wdir
            .as_ref()
            .map(|d| windows::core::PCWSTR(d.as_ptr()))
            .unwrap_or(windows::core::PCWSTR::null()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };

    // SAFETY: struktura je vyplněná dle kontraktu API a řetězce žijí
    // po celou dobu volání.
    unsafe { ShellExecuteExW(&mut info) }.map_err(|e| {
        if e.code() == windows::Win32::Foundation::ERROR_CANCELLED.to_hresult() {
            Error::Odmitnuto
        } else {
            Error::Spawn(format!("{e}"))
        }
    })
}
