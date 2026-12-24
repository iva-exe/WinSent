//! WinsentSetup — jediný soubor, který dostane tester.
//!
//! Spuštění bez parametrů = okno s tlačítkem Nainstalovat:
//!   1. stáhne z repozitáře seznam souborů vydání s otisky
//!   2. porovná s tím, co je na disku (všechno sedí → jen prověří službu)
//!   3. stáhne, co nesedí, a ověří otisky
//!   4. zastaví službu, vymění soubory, zaregistruje a spustí ji
//!   5. udělá zástupce a záznam v Programech a funkcích
//!
//! `WinsentSetup.exe /uninstall` = odeber všechno.
//! `WinsentSetup.exe /repair`    = (re)startuj službu z nainstalovaných
//!                                 souborů, bez sítě (tlačítko v aplikaci).
//! `WinsentSetup.exe /quiet`     = okno, které se spustí i zavře samo
//!                                 (tudy jde aktualizace z aplikace).
//! `WinsentSetup.exe /headless`  = bez okna, výpis do konzole (skripty).
//!
//! Manifest si vynutí práva správce, takže se tester nemusí trefovat
//! do „spustit jako správce" — Windows se zeptají samy.
//!
//! Podsystém je „windows", ne „console": jinak by u grafického
//! instalátoru bliklo černé okno. V headless režimu se konzole rodiče
//! připojí ručně, aby výpis měl kam jít.
#![windows_subsystem = "windows"]

mod gui;
mod service;
mod shell;

use instalace::{http, vydani, zapis};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Odkud se berou binárky. Veřejný repozitář, takže tester
/// nepotřebuje účet ani přístup.
const RAW_HOST: &str = "raw.githubusercontent.com";
const API_HOST: &str = "api.github.com";
const REPO: &str = "iva-exe/WinSent";

const FILES: &[&str] = &["syswatch.exe", "syswatch-ui.exe"];
const SETUP: &str = "WinsentSetup.exe";

/// Kroky instalace tak, jak je vidí uživatel v okně.
const INSTALL_STEPS: &[&str] = &[
    "Zjišťuji aktuální verzi",
    "Stahuji soubory",
    "Zastavuji službu",
    "Zapisuji soubory",
    "Registruji a spouštím službu",
    "Zástupce a záznam v systému",
];

const UNINSTALL_STEPS: &[&str] = &[
    "Zavírám aplikaci a zastavuji službu",
    "Odebírám službu",
    "Uklízím soubory a zástupce",
];

const REPAIR_STEPS: &[&str] = &["Zastavuji službu", "Registruji a spouštím službu"];

/// Odinstalace doběhla a po skončení procesu se má smazat i tahle
/// binárka se složkou (viz `naplanuj_uklid`).
static UKLID_PO_KONCI: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Hlášení průběhu. Okno i konzole dostávají totéž — jen to jinak
/// ukazují, takže se logika instalace nemusí ptát, kde zrovna běží.
trait Report {
    /// Začal krok `idx`, popisek pod pruhem je `status`.
    fn step(&mut self, idx: usize, status: &str);
    /// Jen změna řádku pod pruhem (stahování, opakované pokusy).
    fn status(&mut self, status: &str);
    /// 0.0–1.0, nebo `None` pro neurčitý pruh.
    fn progress(&mut self, p: Option<f32>);
}

/// Hlášení do okna.
struct GuiReport {
    state: gui::Shared,
    note: gui::Notifier,
}

impl Report for GuiReport {
    fn step(&mut self, idx: usize, status: &str) {
        if let Ok(mut s) = self.state.lock() {
            s.step(idx, status);
        }
        self.note.tick();
    }
    fn status(&mut self, status: &str) {
        if let Ok(mut s) = self.state.lock() {
            s.status = status.into();
        }
        self.note.tick();
    }
    fn progress(&mut self, p: Option<f32>) {
        if let Ok(mut s) = self.state.lock() {
            s.progress = p;
        }
        self.note.tick();
    }
}

/// Hlášení do konzole (headless).
struct ConsoleReport;

impl Report for ConsoleReport {
    fn step(&mut self, idx: usize, status: &str) {
        println!("  [{}] {}", idx + 1, status);
    }
    fn status(&mut self, status: &str) {
        println!("      {status}");
    }
    fn progress(&mut self, _p: Option<f32>) {}
}

fn main() {
    jen_systemove_knihovny();
    let args: Vec<String> = std::env::args()
        .skip(1)
        .map(|a| a.to_ascii_lowercase())
        .collect();
    let has = |names: &[&str]| args.iter().any(|a| names.contains(&a.as_str()));

    let uninstall = has(&["/uninstall", "--uninstall", "/u"]);
    let headless = has(&["/headless", "--headless"]);
    // Tichý režim = okno, které se spustí i zavře samo. Tudy chodí
    // aktualizace z aplikace: uživatel klikl v aplikaci, takže se ho
    // nemá cenu ptát znovu — ale vidět, co se děje, chce.
    let quiet = has(&["/quiet", "--quiet", "/q", "/s", "/silent"]);
    // Oprava z aplikace. Bez sítě jde jen tehdy, když jsou binárky na
    // disku — jinak je stejně potřeba je stáhnout, a to umí instalace.
    let repair = !uninstall
        && has(&["/repair", "--repair"])
        && FILES.iter().all(|n| install_dir().join(n).is_file());

    if headless {
        // Podsystém je „windows", takže vlastní konzoli nemáme —
        // připojíme se k té, ze které nás spustili.
        attach_console();
        println!(
            "  Winsent — {}",
            if uninstall {
                "odinstalace"
            } else if repair {
                "oprava"
            } else {
                "instalace"
            }
        );
        let mut rep = ConsoleReport;
        let r = if uninstall {
            do_uninstall(&mut rep)
        } else if repair {
            do_repair(&mut rep)
        } else {
            do_install(&mut rep, quiet)
        };
        naplanuj_uklid();
        match r {
            Ok(msg) => {
                println!("\n  {msg}");
                std::process::exit(0);
            }
            Err(e) => {
                println!("\n  CHYBA: {e}");
                std::process::exit(1);
            }
        }
    }

    let (title, subtitle, steps, primary, footer) = if uninstall {
        (
            "Odebrat Winsent",
            "monitor a správa Windows",
            UNINSTALL_STEPS,
            "Odebrat",
            "Odebere službu, aplikaci i zástupce; nasbíraná data zůstanou.",
        )
    } else if repair {
        (
            "Opravit Winsent",
            "monitor a správa Windows",
            REPAIR_STEPS,
            "Opravit",
            "Znovu spustí službu z nainstalovaných souborů; nic nestahuje.",
        )
    } else {
        (
            "Winsent",
            "monitor a správa Windows",
            INSTALL_STEPS,
            "Nainstalovat",
            "Nainstaluje se do Program Files a spustí jako služba.",
        )
    };
    let state: gui::Shared = Arc::new(Mutex::new(gui::State::new(
        title, subtitle, steps, primary, footer,
    )));

    let action: gui::Action = Arc::new(move |st: gui::Shared, note: gui::Notifier| {
        let mut rep = GuiReport {
            state: Arc::clone(&st),
            note,
        };
        let r = if uninstall {
            do_uninstall(&mut rep)
        } else if repair {
            do_repair(&mut rep)
        } else {
            do_install(&mut rep, quiet)
        };
        if let Ok(mut s) = st.lock() {
            match r {
                Ok(msg) => s.finish(&msg),
                Err(e) => s.fail(&e),
            }
        }
        note.tick();
    });

    // Opravu spouští tlačítko v aplikaci a uživatel už potvrdil UAC —
    // ptát se ho potřetí nemá smysl. Okno ale zůstane otevřené, ať je
    // vidět, jak to dopadlo.
    gui::run(state, action, quiet || repair, quiet);
    naplanuj_uklid();
}

/// Po odinstalaci smaže tuhle binárku a složku instalace.
///
/// Odinstalace přes Programy a funkce běží právě z kopie
/// `Program Files\Winsent\WinsentSetup.exe` a běžící .exe smazat nejde.
/// Dřív tu stál jen komentář „smaže se po restartu", ale nic to
/// nezařídilo — soubor i složka zůstávaly natrvalo. Úklid proto dělá
/// samostatný `cmd.exe`, který chvíli počká, až tenhle proces skončí.
///
/// Ne `MoveFileEx(…DELAY_UNTIL_REBOOT)`: kdo by před restartem znovu
/// nainstaloval, tomu by boot smazal čerstvou kopii instalátoru a s ní
/// i funkční odinstalaci.
fn naplanuj_uklid() {
    use std::os::windows::process::CommandExt;
    if !UKLID_PO_KONCI.load(std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let dir = install_dir();
    let setup = dir.join(SETUP);
    // Uvozovky jen kolem cest, ne kolem celé řádky: `cmd /c` s řádkou,
    // která nezačíná uvozovkou, nic neodstraňuje. Proto raw_arg —
    // `arg` by uvozovkami obalil celý příkaz.
    let prikaz = format!(
        "/d /c ping -n 4 127.0.0.1 >nul & del /f /q \"{}\" & rmdir \"{}\"",
        setup.display(),
        dir.display()
    );
    // Jen CREATE_NO_WINDOW, ne DETACHED_PROCESS: odpojený cmd by neměl
    // konzoli a `ping` by si pak otevřel vlastní okno. Pracovní složka
    // mimo instalaci, jinak by ji cmd držel a `rmdir` by neprošel.
    // Ne TEMP: `cmd` hledá programy napřed v pracovní složce a `ping.exe`
    // podstrčený do TEMPu by tu běžel jako správce.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = std::process::Command::new(system32("cmd.exe"))
        .raw_arg(prikaz)
        .current_dir(system32(""))
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

/// Připojí konzoli rodiče, aby měl headless výpis kam jít.
fn attach_console() {
    use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    // SAFETY: selhání (spuštěno bez konzole) se ignoruje — výpis pak
    // prostě nikam nejde, což je u headless z plochy v pořádku.
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

/// Strop odpovědi API: nese i rozdíly změněných souborů, mívá megabajty.
const MAX_COMMIT: usize = 32 * 1024 * 1024;
/// Strop seznamu souborů vydání (má pár set bajtů).
const MAX_MANIFEST: usize = 1024 * 1024;

/// Zjistí commit, na kterém repozitář právě stojí.
///
/// Proč tahle oklika: `raw.githubusercontent.com` drží soubory
/// v CDN cache 5 minut a **ignoruje query parametry**, takže se
/// stará verze nedá „obejít" přidáním `?t=`. Horší než zpoždění je
/// ale míchání — cache může vydat starou `version.txt` k novým
/// binárkám a instalace by tiše skončila s nesouhlasnými soubory.
///
/// Adresa s konkrétním commitem je naproti tomu neměnná: nový commit
/// = jiná cesta = žádná stará cache. Všechny soubory se pak stahují
/// z jednoho a téhož commitu.
fn latest_commit() -> Result<String, String> {
    let body = http::get(API_HOST, &format!("/repos/{REPO}/commits/main"), MAX_COMMIT, |_| {})
        .map_err(|e| format!("{e}"))?;
    let text = String::from_utf8_lossy(&body);
    // Odpověď začíná {"sha":"…"} — první výskyt je commit, který
    // hledáme. Kvůli jednomu poli se JSON knihovna tahat nemusí.
    let pos = text
        .find("\"sha\":\"")
        .ok_or("odpověď GitHubu neobsahuje commit")?;
    let sha: String = text[pos + 7..]
        .chars()
        .take_while(|c| c.is_ascii_hexdigit())
        .collect();
    if sha.len() < 7 {
        return Err("GitHub vrátil neplatný commit".into());
    }
    Ok(sha)
}

/// Dynamicky načítané knihovny taky jen ze System32 (staticky linkované
/// hlídá `/DEPENDENTLOADFLAG` v build.rs).
fn jen_systemove_knihovny() {
    use windows::Win32::System::LibraryLoader::{
        SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    // SAFETY: jen nastavuje chování tohohle procesu.
    unsafe {
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
}

/// Plná cesta k programu Windows.
///
/// Nikdy jen jméno: `Command` hledá napřed ve složce, odkud běžíme,
/// a to jsou u instalátoru Stažené soubory. Cizí `taskkill.exe` vedle
/// něj by se pustil s právy správce. Cestu dávají Windows, ne proměnná
/// prostředí, tu si může uživatelský účet přepsat.
fn system32(jmeno: &str) -> PathBuf {
    use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut buf = [0u16; 260];
    // SAFETY: buffer má délku, kterou dostane API.
    let n = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    let dir = if n == 0 || n > buf.len() {
        r"C:\Windows\System32".to_string()
    } else {
        String::from_utf16_lossy(&buf[..n])
    };
    if jmeno.is_empty() {
        PathBuf::from(dir)
    } else {
        PathBuf::from(dir).join(jmeno)
    }
}

/// Složka podle Windows, ne podle prostředí (viz `system32`).
fn znama_slozka(id: &windows::core::GUID, nahradni: &str) -> PathBuf {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    // SAFETY: řetězec od API se přečte a hned uvolní.
    unsafe {
        let Ok(p) = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) else {
            return nahradni.into();
        };
        let s = p.to_string();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from).unwrap_or_else(|_| nahradni.into())
    }
}

fn install_dir() -> PathBuf {
    use windows::Win32::UI::Shell::FOLDERID_ProgramFiles;
    znama_slozka(&FOLDERID_ProgramFiles, r"C:\Program Files").join("Winsent")
}

fn program_data() -> PathBuf {
    use windows::Win32::UI::Shell::FOLDERID_ProgramData;
    znama_slozka(&FOLDERID_ProgramData, r"C:\ProgramData")
}

fn start_menu_lnk() -> PathBuf {
    program_data().join(r"Microsoft\Windows\Start Menu\Programs\Winsent.lnk")
}

/// Verze, kterou má nainstalovaná kopie (soubor vedle binárek).
fn installed_version() -> Option<String> {
    std::fs::read_to_string(install_dir().join("version.txt"))
        .ok()
        .map(|s| s.trim().to_string())
}

fn mb(bytes: usize) -> String {
    format!("{:.1} MB", bytes as f64 / 1e6)
}

/// `aktualizace` = spuštěno z aplikace (`/quiet`): okno se po úspěchu
/// zavře samo, takže co není úspěch, musí skončit chybou.
fn do_install(rep: &mut dyn Report, aktualizace: bool) -> Result<String, String> {
    let dir = install_dir();
    zapis::uklid_odlozene(&dir);

    // ── 1. Jaká verze je v repu ────────────────────────────────────
    rep.step(0, "ptám se GitHubu na nejnovější verzi…");
    // Shodná verze sama o sobě neznamená, že aplikace funguje: binárky
    // mohly zmizet, služba mohla zůstat zastavená. Za „nainstalováno"
    // se považuje až verze + soubory, které sedí s otisky vydání.
    let files_ok = FILES.iter().all(|n| dir.join(n).is_file());
    let zjisti = || -> Result<(String, vydani::Vydani), String> {
        let sha = latest_commit()?;
        let base = format!("/{REPO}/{sha}/release");
        let seznam = http::get(RAW_HOST, &format!("{base}/manifest.txt"), MAX_MANIFEST, |_| {})
            .map_err(|e| format!("{e}"))?;
        Ok((base, vydani::precti(&String::from_utf8_lossy(&seznam))?))
    };
    let (base, vydani) = match zjisti() {
        Ok(v) => v,
        // Bez GitHubu (offline, firewall, vyčerpaný limit API) se dřív
        // skončilo tady — a zastavená služba zůstala stát, přestože
        // binárky na disku byly v pořádku a stačilo ji nastartovat.
        // Když je čím, nastartuje se aspoň nainstalovaná verze.
        Err(e) if files_ok => {
            rep.step(4, "GitHub nedostupný — kontroluji nainstalovanou službu…");
            service::install(&dir.join("syswatch.exe"))?;
            service::start_and_wait()?;
            launch_ui(&dir);
            // Z aplikace jde o aktualizaci a ta neproběhla. `Ok` by tiché
            // okno zavřelo: uživatel klikl „Aktualizovat", okno bliklo
            // a zůstala stará verze bez jediného slova proč. Chyba okno
            // nechá otevřené.
            if aktualizace {
                return Err(format!(
                    "Aktualizace neproběhla: kontrola verze nevyšla ({e}).\n\
                     Služba běží s nainstalovanou verzí; zkus to za chvíli znovu."
                ));
            }
            return Ok(format!(
                "Kontrola verze nevyšla ({e}).\n\
                 Služba běží s nainstalovanou verzí; aktualizaci zkus později."
            ));
        }
        Err(e) => return Err(e),
    };
    let version = vydani.verze.clone();
    // Stahuje se jen to, co na disku chybí nebo nesedí. Instalátor sám
    // se mění zřídka a služba ne v každém vydání.
    let nesedi: Vec<&vydani::Soubor> = vydani
        .soubory
        .iter()
        .filter(|s| !s.sedi_na_disku(&dir))
        .collect();
    match installed_version() {
        Some(v) if v == version && nesedi.is_empty() => {
            // Nic se nestahuje, ale služba se prověří a v případě
            // potřeby nastartuje. Tím je „spusť instalátor znovu"
            // jediná rada, kterou tester kdy potřebuje — opraví to
            // i zastavenou službu, kterou by jinak nikdo nezvedl.
            rep.step(4, "verze je aktuální, kontroluji službu…");
            service::install(&dir.join("syswatch.exe"))?;
            service::start_and_wait()?;
            launch_ui(&dir);
            return Ok(format!(
                "Winsent {v} je aktuální a služba běží. Najdeš ho v nabídce Start."
            ));
        }
        Some(v) if v == version => rep.status(&format!("opravuji poškozené soubory verze {v}")),
        Some(v) => rep.status(&format!("nainstalováno {v} → aktualizuji na {version}")),
        None => rep.status(&format!("instaluji {version}")),
    }

    // ── 2. Stažení do paměti ───────────────────────────────────────
    // Nejdřív se stáhne všechno, teprve pak se sahá na disk: když
    // spadne síť uprostřed, zůstane funkční stará instalace.
    rep.step(1, "stahuji…");
    let mut payload: Vec<(&vydani::Soubor, Vec<u8>)> = Vec::new();
    for (i, soubor) in nesedi.iter().enumerate() {
        let name = soubor.jmeno.as_str();
        // Průběžné hlášení po 256 KiB — každý blok zvlášť by okno
        // budil stokrát za sekundu bez jediné nové informace.
        let mut last = 0usize;
        let data = http::get(RAW_HOST, &format!("{base}/{name}"), soubor.velikost as usize, |n| {
            if n >= last + 256 * 1024 {
                last = n;
                rep.status(&format!("{name} — staženo {}", mb(n)));
            }
        })
        .map_err(|e| format!("{name}: {e}"))?;
        // Půlka souboru, chybová stránka nebo cokoli změněného cestou se
        // pozná tady, ne až při spuštění.
        if !soubor.sedi(&data) {
            return Err(format!(
                "{name} se nestáhl v pořádku ({} B), zkus to za chvíli znovu",
                data.len()
            ));
        }
        rep.status(&format!("{name} — {}", mb(data.len())));
        rep.progress(Some((i + 1) as f32 / nesedi.len() as f32 * 0.5));
        payload.push((soubor, data));
    }

    // ── 3. Zápis na disk ───────────────────────────────────────────
    rep.step(2, "zastavuji službu a zavírám okno aplikace…");
    rep.progress(None);
    service::stop_and_wait()?;
    // Běžící okno aplikace drží vlastní .exe zamčený.
    let _ = std::process::Command::new(system32("taskkill.exe"))
        .args(["/IM", "syswatch-ui.exe", "/F"])
        .output();
    std::thread::sleep(std::time::Duration::from_millis(500));

    // Od téhle chvíle je systém rozestavěný: služba stojí a soubory
    // se přepisují. Cokoliv od teď selže, nesmí uživatele nechat bez
    // monitoringu — proto se výsledek zachytí a služba se v každém
    // případě vrátí do běhu.
    rep.step(3, "zapisuji do Program Files…");
    let outcome = write_payload(&dir, &payload, &version);

    let total_kb = (vydani.soubory.iter().map(|s| s.velikost).sum::<u64>() / 1024) as u32;
    match outcome {
        Ok(()) => {}
        Err(e) => {
            rep.status("instalace selhala — vracím službu do běhu…");
            let back = service::install(&dir.join("syswatch.exe"))
                .and_then(|()| service::start_and_wait());
            return Err(match back {
                Ok(()) => format!("{e}\nSlužba zase běží, měření pokračuje."),
                Err(e2) => format!(
                    "{e}\nNavíc se nepodařilo nastartovat službu ({e2}) — zkus to znovu."
                ),
            });
        }
    }

    // ── 4. Služba a zápisy do systému ──────────────────────────────
    rep.step(4, "registruji a spouštím službu…");
    rep.progress(Some(0.8));
    service::install(&dir.join("syswatch.exe"))?;
    service::start_and_wait()?;

    rep.step(5, "zástupce v nabídce Start…");
    rep.progress(Some(0.95));
    if let Err(e) = shell::create_shortcut(&dir.join("syswatch-ui.exe"), &start_menu_lnk()) {
        rep.status(&format!("zástupce se nepodařilo vytvořit: {e}"));
    }
    if let Err(e) = shell::register_uninstall(&dir.join(SETUP), &dir, &version, total_kb)
    {
        rep.status(&format!("záznam v Programech a funkcích se nepodařilo vytvořit: {e}"));
    }

    launch_ui(&dir);

    Ok(format!(
        "Hotovo — Winsent {version} je nainstalovaný a služba běží.\n\
         Aplikace se otevřela; najdeš ji taky v nabídce Start."
    ))
}

/// Vymění soubory a zapíše verzi.
///
/// Mezi soubory je i instalátor sám: aplikace ho odsud pouští na
/// aktualizaci i opravu a odinstalace přes Programy a funkce taky.
fn write_payload(
    dir: &Path,
    payload: &[(&vydani::Soubor, Vec<u8>)],
    version: &str,
) -> Result<(), String> {
    zapis::vymen(dir, payload, 20)?;
    // Verze se zapisuje až nakonec: kdyby zápis binárek selhal,
    // zůstane u nich sedět stará verze a příští spuštění instalátoru
    // je opraví. Nová verze u starých souborů by opravu zablokovala.
    let p = dir.join("version.txt");
    std::fs::write(&p, version).map_err(|e| format!("nelze zapsat {}: {e}", p.display()))
}

/// Spustí aplikaci pod přihlášeným uživatelem.
///
/// Instalátor běží jako správce, ale aplikace musí běžet pod běžným
/// uživatelem (SPEC 2.1). Explorer je spuštěný pod ním, takže
/// spuštění „přes něj" práva vrátí na normální úroveň.
fn launch_ui(dir: &Path) {
    // explorer.exe leží o složku výš než System32.
    let windows = system32("");
    let _ = std::process::Command::new(windows.parent().unwrap_or(&windows).join("explorer.exe"))
        .arg(dir.join("syswatch-ui.exe"))
        .spawn();
}

/// Oprava z aplikace (`/repair`): srovná registraci služby a nastartuje
/// ji znovu z nainstalovaných souborů. Síť nepoužívá vůbec.
///
/// Službu napřed zastaví, i když běží: tudy chodí i „restart služby"
/// z Nastavení (přesun databáze se provede až při jejím startu)
/// a `start_and_wait` by běžící službu nechal, jak je.
fn do_repair(rep: &mut dyn Report) -> Result<String, String> {
    let dir = install_dir();
    rep.step(0, "zastavuji službu…");
    rep.progress(None);
    service::stop_and_wait()?;
    rep.step(1, "registruji a spouštím službu…");
    service::install(&dir.join("syswatch.exe"))?;
    service::start_and_wait()?;
    Ok(match installed_version() {
        Some(v) if !v.is_empty() => format!("Služba běží (Winsent {v})."),
        _ => "Služba běží.".into(),
    })
}

fn do_uninstall(rep: &mut dyn Report) -> Result<String, String> {
    rep.step(0, "zavírám aplikaci a zastavuji službu…");
    let _ = std::process::Command::new(system32("taskkill.exe"))
        .args(["/IM", "syswatch-ui.exe", "/F"])
        .output();
    service::stop_and_wait()?;

    rep.step(1, "odebírám službu…");
    rep.progress(Some(0.4));
    service::uninstall()?;

    // ETW sessions přežijí konec procesu — bez tohohle by po
    // odinstalaci zůstaly viset v systému.
    for s in ["syswatch-rt", "syswatch-blackbox"] {
        let _ = std::process::Command::new(system32("logman.exe"))
            .args(["stop", s, "-ets"])
            .output();
    }

    rep.step(2, "uklízím soubory a zástupce…");
    rep.progress(Some(0.8));
    let _ = std::fs::remove_file(start_menu_lnk());
    shell::unregister_uninstall();
    let dir = install_dir();
    shell::remove_autostart(&dir);
    // Značka „výchozí spouštění už nastaveno" (autostart.rs v UI). Bez
    // ní se nová instalace zachová jako první — položka Run se právě
    // smazala a jinak by se už nikdy sama nezapnula. Jen pro uživatele,
    // pod kterým instalátor běží; jiné profily z elevovaného procesu
    // spolehlivě nenajdeme.
    if let Some(appdata) = std::env::var_os("APPDATA") {
        zapis::uklid_profil(&PathBuf::from(appdata).join("Winsent"));
    }

    for name in FILES.iter().chain(["version.txt", SETUP].iter()) {
        let _ = std::fs::remove_file(dir.join(name));
    }
    zapis::uklid_odlozene(&dir);
    let _ = std::fs::remove_dir(&dir);
    // Kopie instalátoru v Program Files smazat nejde, když odinstalace
    // běží právě z ní (Programy a funkce). Dosmaže ji úklid po skončení.
    if dir.exists() {
        UKLID_PO_KONCI.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    let data = program_data().join("syswatch");
    Ok(format!(
        "Winsent je odebraný. Tvoje data zůstala, smaž je ručně, pokud je nechceš:\n\
         {}\n\
         %APPDATA%\\Winsent\n\
         %LOCALAPPDATA%\\cz.hexel.syswatch",
        data.display()
    ))
}
