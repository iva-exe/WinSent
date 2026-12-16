//! Priority vláken — retenční smyčka a flusher běží na BELOW_NORMAL
//! (SPEC kap. 3.4, 8), aby údržba nikdy nekonkurovala sběru ani systému.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Threading::{
    GetCurrentThread, GetThreadTimes, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
    THREAD_PRIORITY_TIME_CRITICAL,
};

use crate::Error;

/// Sníží prioritu aktuálního vlákna na BELOW_NORMAL.
pub fn set_current_thread_below_normal() -> Result<(), Error> {
    // SAFETY: GetCurrentThread vrací pseudo-handle, který se nezavírá.
    let ok = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
    ok.map_err(|e| Error::Win32 {
        call: "SetThreadPriority",
        code: e.code().0,
    })
}

/// Zvedne prioritu aktuálního vlákna na TIME_CRITICAL — výhradně pro
/// heartbeat detekce záseku (SPEC kap. 3.3): vlákno nesmí samo uvíznout
/// za zátěží, kterou má měřit. NIKDY nepoužít pro pracovní vlákna.
pub fn set_current_thread_time_critical() -> Result<(), Error> {
    // SAFETY: GetCurrentThread vrací pseudo-handle, který se nezavírá.
    let ok = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
    ok.map_err(|e| Error::Win32 {
        call: "SetThreadPriority",
        code: e.code().0,
    })
}

// ── Strop pro práci na pozadí ──────────────────────────────────────
//
// Nižší priorita nestačí: hlídá jen, kdo ustoupí, ne kolik se spálí.
// Index disku, rozbor souborů a ikony si po startu vzaly celé jádro,
// což je na dvanácti vláknech 8 %, ale na dvou 50 % po celé minuty.
// Strop je proto podíl z CELÉHO procesoru a všechna omezená vlákna
// čerpají z jedné fronty, takže se nesčítají.

/// Do kdy je rozpočet práce na pozadí vyčerpaný.
static FRONTA: Mutex<Option<Instant>> = Mutex::new(None);

/// Služba končí: nebrzdit, ať na ni instalátor nečeká.
static KONEC: AtomicBool = AtomicBool::new(false);

/// Pustí brzdu všem vláknům a řekne dlouhé práci, ať skončí.
pub fn ukonci_praci() {
    KONEC.store(true, Ordering::SeqCst);
}

/// Má dlouhá práce skončit? (viz `ukonci_praci`)
pub fn konci_se() -> bool {
    KONEC.load(Ordering::Relaxed)
}

/// Nejdelší spánek naráz, ať vlákno pozná zastavení služby. Zbytek
/// dluhu zůstává ve frontě a doplatí se při dalším nádechu.
const NEJDELSI_SPANEK: Duration = Duration::from_millis(400);
/// Nejvyšší dluh. Jedna dlouhá operace bez nádechu nesmí práci
/// zastavit na minuty.
const NEJVYSSI_DLUH: Duration = Duration::from_secs(10);

#[derive(Clone, Copy)]
struct Strop {
    /// Kolik jader smí práce na pozadí dohromady vytížit.
    jader: f64,
    /// Čas procesoru vlákna při posledním nádechu.
    cpu: Duration,
}

/// Podíl z celého procesoru pro práci, o kterou si nikdo neřekl…
pub const PODIL_TISE: f64 = 0.05;
/// …a pro práci, na jejíž výsledek někdo čeká (první index, obnova po
/// hledání, jména a ikony běžících programů). Na dvou jádrech bylo
/// původních 15 a 30 % pořád znát: k tomu se přičte okno a měření.
pub const PODIL_CEKA_SE: f64 = 0.10;

thread_local! {
    static STROP: Cell<Option<Strop>> = const { Cell::new(None) };
}

/// Omezí tohle vlákno na `podil` celého procesoru (0–1). Platí jen
/// v místech, kde se volá `nadech`.
pub fn omez_vlakno(podil: f64) {
    let jader = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
    STROP.set(Some(Strop {
        jader: jader * podil.clamp(0.01, 1.0),
        cpu: cas_vlakna(),
    }));
}

/// Místo, kde se dlouhá práce smí pozdržet. V neomezeném vlákně nedělá
/// nic, takže ho smí volat i kód, na který zrovna čeká uživatel.
///
/// Stojí jedno volání jádra: do smyčky přes miliony položek patří jen
/// každých pár tisíc.
pub fn nadech() {
    let Some(strop) = STROP.get() else { return };
    if konci_se() {
        return;
    }
    let cpu = cas_vlakna();
    let spotreba = cpu.saturating_sub(strop.cpu);
    STROP.set(Some(Strop { cpu, ..strop }));
    let pauza = {
        let mut f = FRONTA.lock().unwrap_or_else(|e| e.into_inner());
        let ted = Instant::now();
        let do_kdy = zarad(*f, ted, spotreba, strop.jader);
        *f = Some(do_kdy);
        do_kdy.saturating_duration_since(ted)
    };
    if !pauza.is_zero() {
        std::thread::sleep(pauza.min(NEJDELSI_SPANEK));
    }
}

/// Zaúčtuje `spotreba` času procesoru a vrátí, do kdy je rozpočet pryč.
fn zarad(fronta: Option<Instant>, ted: Instant, spotreba: Duration, jader: f64) -> Instant {
    // Práce začala nejpozději před `spotreba`; o tolik se smí začít
    // účtovat zpětně, jinak by se platila dvakrát. Nevyužitý rozpočet
    // se nestřádá.
    let zacatek = ted.checked_sub(spotreba).unwrap_or(ted);
    let od = fronta.map_or(zacatek, |f| f.max(zacatek));
    (od + spotreba.div_f64(jader.max(0.01))).min(ted + NEJVYSSI_DLUH)
}

/// Čas procesoru (jádro + uživatel), který tohle vlákno spotřebovalo.
fn cas_vlakna() -> Duration {
    let mut t = [FILETIME::default(); 4];
    let [vznik, konec, jadro, uzivatel] = &mut t;
    // SAFETY: pseudo-handle vlastního vlákna, ukazatele na lokální pole.
    let ok = unsafe { GetThreadTimes(GetCurrentThread(), vznik, konec, jadro, uzivatel) };
    if ok.is_err() {
        return Duration::ZERO;
    }
    let ns = |f: &FILETIME| (((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64) * 100;
    Duration::from_nanos(ns(&t[2]) + ns(&t[3]))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[test]
    fn strop_se_deli_mezi_vlakna() {
        let t = Instant::now() + Duration::from_secs(100);
        // 20 ms práce na 0,2 jádra trvá 100 ms, z toho 20 už uběhlo.
        let a = zarad(None, t, MS(20), 0.2);
        assert_eq!(a - t, MS(80));
        // Druhé vlákno ve stejnou chvíli čeká i za to první.
        assert_eq!(zarad(Some(a), t, MS(20), 0.2) - t, MS(180));
        // Víc než celé jádro: samotné vlákno se nebrzdí.
        assert!(zarad(None, t, MS(20), 1.8) <= t);
        // Dávno vyčerpaná fronta nic nepřidává, ale ani nestřádá.
        assert_eq!(zarad(Some(t - MS(5000)), t, MS(20), 0.2) - t, MS(80));
        // Dluh má strop.
        assert_eq!(zarad(None, t, Duration::from_secs(60), 0.2) - t, NEJVYSSI_DLUH);
    }

    /// Opravdové vlákno: bez stropu nic, se stropem drží podíl.
    #[test]
    fn nadech_drzi_podil() {
        std::thread::spawn(|| {
            let prace = |ms: u64| {
                let (t0, c0) = (Instant::now(), cas_vlakna());
                while t0.elapsed() < MS(ms) {
                    std::hint::black_box((0..20_000u64).fold(0, |a, b| a ^ b.wrapping_mul(31)));
                    nadech();
                }
                (cas_vlakna() - c0).as_secs_f64() / t0.elapsed().as_secs_f64()
            };
            let jader = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
            omez_vlakno(0.25 / jader);
            let podil = prace(1500);
            assert!((0.05..0.45).contains(&podil), "čtvrt jádra, naměřeno {podil}");
        })
        .join()
        .unwrap();
    }
}
