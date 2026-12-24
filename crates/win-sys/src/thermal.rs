//! Teplota CPU — degradační kaskáda (SPEC kap. 15.2).
//!
//! Windows teplotu CPU z userspace přímo nedávají. Existují ale cesty,
//! které nepotřebují vlastní kernel driver — a ty se zkoušejí v pořadí
//! od nejpřesnější k nejdostupnější:
//!
//! 1. **PawnIO** — open-source ovladač, který si uživatel nainstaloval
//!    sám (nebo mu ho nabídl LibreHardwareMonitor); služba přes něj čte
//!    čidlo procesoru napřímo (viz `pawnio`).
//! 2. **ACPI thermal zone** (`root\WMI`) — bez cizího nástroje, ale
//!    desktopy tudy často hlásí čipset, ne jádra.
//! 3. **Takty + throttling** — vždy, na 100 % strojů. Nedá stupně, ale
//!    odpoví na otázku, kvůli které se lidi na teplotu ptají:
//!    „zpomaluje mi to kvůli teplu?"
//!
//! Čte se jen z otevřených nástrojů s dohledatelným zdrojákem a
//! bezpečným ovladačem. Dřívější čtení přes WMI z LibreHardwareMonitoru
//! a OpenHardwareMonitoru je pryč: LibreHardwareMonitor WMI od verze
//! 0.9.5 nemá, takže tudy teplota chodila jen ze starých verzí a z OHM
//! — a ty běží na zranitelném ovladači WinRing0.
//!
//! Železné pravidlo: **nikdy nepředstírej číslo, které nemáš.** Když
//! teplotu nikdo nehlásí, `celsius` je `None` a zdroj to řekne nahlas.
//! Vlastní kernel driver se neshipuje — WinRing0 je na blocklistu
//! Microsoftu a destabilizace systému je přesně to, co tenhle nástroj
//! nemá dělat.

/// Odkud teplota přišla. Jde do UI vedle čísla — uživatel má vždycky
/// vidět, čemu věří.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TempSource {
    /// PawnIO — čidlo procesoru napřímo přes ovladač uživatele.
    PawnIo,
    /// ACPI thermal zone — často čipset, ne jádra.
    Acpi,
    /// Teplotu nikdo nehlásí; máme jen takty a throttling.
    Unavailable,
}

impl TempSource {
    pub fn as_str(self) -> &'static str {
        match self {
            TempSource::PawnIo => "PawnIO",
            TempSource::Acpi => "ACPI",
            TempSource::Unavailable => "nedostupné",
        }
    }
}

/// Tepelný stav CPU.
#[derive(Debug, Clone, PartialEq)]
pub struct CpuThermal {
    /// Teplota ve °C, když ji někdo hlásí.
    pub celsius: Option<f32>,
    pub source: TempSource,
    /// Aktuální takt (MHz) a maximum, které procesor umí.
    pub clock_mhz: u32,
    pub max_mhz: u32,
    /// Vytížení CPU v % ve chvíli, kdy se četl takt. Měří se jen
    /// s taktem pod maximem, jinak na něm nezáleží (`None`).
    pub zatez_pct: Option<f32>,
}

/// Od jaké zátěže má nízký takt co říct. V klidu Windows takt stahují
/// samy, aby šetřily.
const ZATEZ_PCT: f32 = 50.0;
/// Jak dlouhý úsek se kvůli zátěži měří.
const MERENI: std::time::Duration = std::time::Duration::from_millis(150);

/// Je takt citelně pod maximem? 95 % — malé odchylky jsou běžné.
fn pod_maximem(clock_mhz: u32, max_mhz: u32) -> bool {
    max_mhz > 0 && (clock_mhz as f32) < (max_mhz as f32 * 0.95)
}

/// Vytížení CPU v % mezi dvěma čteními kumulativních časů.
fn zatez(a: crate::sysinfo::SystemTimes, b: crate::sysinfo::SystemTimes) -> Option<f32> {
    // Kernel čas v sobě má i nečinnost.
    let celkem = b.kernel.saturating_sub(a.kernel) + b.user.saturating_sub(a.user);
    let klid = b.idle.saturating_sub(a.idle).min(celkem);
    (celkem > 0).then(|| ((celkem - klid) as f64 / celkem as f64 * 100.0) as f32)
}

fn zmer_zatez() -> Option<f32> {
    let a = crate::sysinfo::system_times().ok()?;
    std::thread::sleep(MERENI);
    zatez(a, crate::sysinfo::system_times().ok()?)
}

/// Běží stroj právě na baterii? Neznámý stav a stolní počítač = ne.
/// Levné, jde volat v cyklu.
pub fn na_baterii() -> bool {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut st = SYSTEM_POWER_STATUS::default();
    // SAFETY: struktura se jen vyplní, žádné vlastnictví.
    unsafe { GetSystemPowerStatus(&mut st) }.is_ok() && st.ACLineStatus == 0
}

impl CpuThermal {
    /// Běží procesor při zátěži pod svým maximem, tedy je něčím brzděný?
    /// V klidu a bez známé zátěže ne — nízký takt je tam úspora.
    pub fn throttling(&self) -> bool {
        self.zatez_pct.is_some_and(|z| z > ZATEZ_PCT)
            && pod_maximem(self.clock_mhz, self.max_mhz)
    }
}

/// Přečte tepelný stav CPU celou kaskádou.
///
/// Volá se **po 5–10 s, ne v sekundovém cyklu** — krok 1 sahá na
/// ovladač, krok 2 na WMI a s taktem pod maximem se 150 ms čeká na
/// změření zátěže. COM musí být na vlákně
/// inicializované (`wic::init_com_for_thread`).
pub fn cpu_thermal(n_cpus: usize) -> CpuThermal {
    let takty = || crate::sysinfo::cpu_clocks(n_cpus).unwrap_or((0, 0));
    let (mut clock_mhz, mut max_mhz) = takty();
    let mut zatez_pct = None;
    if pod_maximem(clock_mhz, max_mhz) {
        zatez_pct = zmer_zatez();
        // Takt znovu, ať patří k téže chvíli jako zátěž.
        (clock_mhz, max_mhz) = takty();
    }
    // Nula ani 255 °C nejsou teploty, jsou to nepřečtené hodnoty.
    // Zdroj, který vrátí úspěch a proměnnou nechá ležet, poslal
    // do záznamu „CPU 0 °C" jako fakt — radši se jde o krok dál
    // v kaskádě a nakonec se přizná, že teplotu nikdo nehlásí.
    let ok = |c: f32| (5.0..=120.0).contains(&c).then_some(c);
    let (celsius, source) = crate::pawnio::cpu_temp()
        .and_then(ok)
        .map(|c| (Some(c), TempSource::PawnIo))
        .or_else(|| acpi_temp().and_then(ok).map(|c| (Some(c), TempSource::Acpi)))
        .unwrap_or((None, TempSource::Unavailable));
    CpuThermal {
        celsius,
        source,
        clock_mhz,
        max_mhz,
        zatez_pct,
    }
}

// ── ACPI thermal zone ───────────────────────────────────────────

/// Teplota z ACPI thermal zone. Desktopy tudy hlásí spíš čipset než
/// jádra — proto je až za PawnIO a v UI se u ní ukazuje zdroj.
fn acpi_temp() -> Option<f32> {
    let rows = crate::wmi::query(
        r"root\WMI",
        "SELECT CurrentTemperature FROM MSAcpi_ThermalZoneTemperature",
        &["CurrentTemperature"],
    );
    // ACPI hlásí desetiny kelvinu.
    rows.iter()
        .filter_map(|r| r.get("CurrentTemperature")?.parse::<f64>().ok())
        .map(|k| (k / 10.0 - 273.15) as f32)
        .filter(|c| (1.0..=125.0).contains(c))
        .fold(None, |acc: Option<f32>, c| {
            Some(acc.map_or(c, |a| a.max(c)))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Throttling se hlásí jen proti známému maximu a při zátěži.
    #[test]
    fn throttling_needs_known_max() {
        let t = CpuThermal {
            celsius: None,
            source: TempSource::Unavailable,
            clock_mhz: 2000,
            max_mhz: 0,
            zatez_pct: Some(90.0),
        };
        assert!(!t.throttling());

        let t = CpuThermal { max_mhz: 4000, ..t };
        assert!(t.throttling());
        // Tentýž takt v klidu nebo bez změřené zátěže nic neznamená.
        for zatez_pct in [Some(5.0), None] {
            assert!(!CpuThermal { zatez_pct, ..t.clone() }.throttling());
        }

        let t = CpuThermal {
            clock_mhz: 3900,
            ..t
        };
        assert!(!t.throttling());
    }

    #[test]
    fn zatez_z_kumulativnich_casu() {
        use crate::sysinfo::SystemTimes;
        let a = SystemTimes { idle: 100, kernel: 200, user: 50 };
        let b = SystemTimes { idle: 130, kernel: 260, user: 90 };
        // 100 jednotek celkem, z toho 30 nečinnost.
        assert_eq!(zatez(a, b), Some(70.0));
        assert_eq!(zatez(a, a), None);
    }

    // Kaskáda vždy něco vrátí a nikdy si teplotu nevymyslí: buď je
    // číslo se skutečným zdrojem, nebo None a „nedostupné".
    #[test]
    fn cascade_never_fakes_a_number() {
        crate::wic::init_com_for_thread();
        let n = std::thread::available_parallelism().map_or(1, |n| n.get());
        let t = cpu_thermal(n);
        match t.celsius {
            Some(c) => {
                assert_ne!(t.source, TempSource::Unavailable);
                assert!((1.0..=125.0).contains(&c), "nesmyslná teplota {c}");
            }
            None => assert_eq!(t.source, TempSource::Unavailable),
        }
        // Takty jsou dostupné vždy — to je smysl posledního stupně.
        assert!(t.max_mhz > 0, "maximální takt se nepodařilo přečíst");
    }
}
