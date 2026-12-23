//! Místní čas: v odpovědích čitelný, v dotazech „YYYY-MM-DD HH:MM“.

use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::Time::{
    FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
    TzSpecificLocalTimeToSystemTime,
};

/// Sekund mezi 1601 (FILETIME) a 1970 (unix).
const POSUN: i64 = 11_644_473_600;

pub fn ted() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Unix čas → „2026-12-23 21:37:05“ místního času. Prázdné = neznámý.
pub fn text(ts: i64) -> String {
    let Some(tik) = ts.checked_add(POSUN).and_then(|s| s.checked_mul(10_000_000)) else {
        return String::new();
    };
    if ts <= 0 {
        return String::new();
    }
    let ft = FILETIME {
        dwLowDateTime: tik as u32,
        dwHighDateTime: (tik >> 32) as u32,
    };
    let (mut utc, mut mistni) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: všechny ukazatele míří na platné místní proměnné.
    let ok = unsafe {
        FileTimeToSystemTime(&ft, &mut utc).is_ok()
            && SystemTimeToTzSpecificLocalTime(None, &utc, &mut mistni).is_ok()
    };
    if !ok {
        return String::new();
    }
    let t = mistni;
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

/// „2026-12-23 21:37[:05]“ (i s „T“) nebo jen datum → unix čas.
pub fn precti(s: &str) -> Option<i64> {
    let cisla: Vec<u16> = s
        .trim()
        .split(['-', ' ', ':', 'T'])
        .map(|x| x.parse().ok())
        .collect::<Option<_>>()?;
    if !matches!(cisla.len(), 3 | 5 | 6) {
        return None;
    }
    let c = |i: usize| cisla.get(i).copied().unwrap_or(0);
    let mistni = SYSTEMTIME {
        wYear: c(0),
        wMonth: c(1),
        wDay: c(2),
        wHour: c(3),
        wMinute: c(4),
        wSecond: c(5),
        ..Default::default()
    };
    let (mut utc, mut ft) = (SYSTEMTIME::default(), FILETIME::default());
    // SAFETY: všechny ukazatele míří na platné místní proměnné.
    unsafe {
        TzSpecificLocalTimeToSystemTime(None, &mistni, &mut utc).ok()?;
        SystemTimeToFileTime(&utc, &mut ft).ok()?;
    }
    let tik = (i64::from(ft.dwHighDateTime) << 32) | i64::from(ft.dwLowDateTime);
    Some(tik / 10_000_000 - POSUN)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tam_a_zpatky() {
        for ts in [1_787_788_000, 1_782_000_000, 1_600_000_061] {
            assert_eq!(precti(&text(ts)), Some(ts));
        }
        assert_eq!(precti("2026-12-23T21:37").map(text).as_deref(), Some("2026-12-23 21:37:00"));
        assert_eq!(precti("2026-12-23").map(text).as_deref(), Some("2026-12-23 00:00:00"));
        for s in ["", "včera", "2026-13-40", "2026-12", "-5"] {
            assert_eq!(precti(s), None, "{s}");
        }
        assert_eq!(text(0), "");
        assert_eq!(text(i64::MAX), "");
    }
}
