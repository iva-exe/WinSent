//! Co návratový kód a výstup příkazu znamenají — česky.
//!
//! Proč zvlášť: winget, Windows Installer i instalátor Visual Studia
//! hlásí neúspěch číslem, které nikomu nic neřekne (-1978335226), a na
//! stderr přitom běžně píšou i úspěšné běhy (rustup-init, git). O tom,
//! jestli to dopadlo, proto rozhoduje jen kód; stderr sám o sobě chyba
//! není a řádky se jako chyba označují podle obsahu.

/// Kdo kód vrátil. Čísla Windows Installeru (1603, 1618…) nejsou
/// jedinečná — u `cargo` nebo vlastního příkazu by jejich význam lhal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Rodina {
    Winget,
    /// msiexec a instalátory/odinstalátory výrobců (kódy MSI přebírají).
    Instalator,
    Jiny,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Vyznam {
    pub ok: bool,
    /// None = není co dodat (nula, nebo kód, kterému nerozumíme).
    pub text: Option<String>,
}

/// Kódy winget (`winget error <kód>`, ověřeno proti winget 1.30).
/// (kód, je to úspěch, co to znamená)
const WINGET: &[(u32, bool, &str)] = &[
    (0x8A15_0001, false, "vnitřní chyba winget"),
    (0x8A15_0006, false, "instalátor programu skončil chybou"),
    (0x8A15_0008, false, "instalátor se nepodařilo stáhnout — zkontroluj připojení"),
    (0x8A15_000F, false, "zdroj winget je poškozený nebo neúplný — pomůže winget source reset"),
    (0x8A15_0010, false, "balíček nemá instalátor pro tenhle počítač"),
    (0x8A15_0011, false, "stažený instalátor nesedí s otiskem v katalogu winget — neinstaloval se; zkus to později"),
    (0x8A15_0014, false, "winget tenhle balíček nezná jako nainstalovaný (nebo takový není)"),
    (0x8A15_0016, false, "zadání odpovídá víc balíčkům"),
    (0x8A15_0019, false, "příkaz potřebuje práva správce"),
    (0x8A15_002B, true, "žádná použitelná aktualizace — program už je aktuální"),
    (0x8A15_002C, false, "některé balíčky se aktualizovat nepodařilo (které, je ve výpisu)"),
    (0x8A15_0030, false, "odinstalátor programu skončil chybou"),
    (0x8A15_0041, false, "podmínky balíčku nebyly odsouhlasené"),
    (0x8A15_0042, false, "winget čekal na odpověď a nedostal ji"),
    (0x8A15_0045, false, "zdroj winget nejde otevřít — zkontroluj připojení"),
    (0x8A15_0046, false, "podmínky zdroje winget nebyly odsouhlasené — spusť jednou winget list v terminálu a odpověz na dotaz"),
    (0x8A15_004F, true, "nabízená verze není novější než nainstalovaná"),
    (0x8A15_0050, false, "winget nezná nainstalovanou verzi, takže neumí rozhodnout o aktualizaci"),
    (0x8A15_0101, false, "program právě běží — zavři ho a zkus to znovu"),
    (0x8A15_0102, false, "právě probíhá jiná instalace — počkej, až doběhne, a zkus to znovu"),
    (0x8A15_0103, false, "soubory programu něco používá — zavři ho a zkus to znovu"),
    (0x8A15_0105, false, "na disku není místo"),
    (0x8A15_0107, false, "instalátor se nepřipojil k internetu"),
    (0x8A15_0109, true, "hotovo, ale dokončí se až po restartu počítače"),
    (0x8A15_010A, false, "instalace potřebuje nejdřív restart počítače"),
    (0x8A15_010B, true, "počítač se restartuje, aby se instalace dokončila"),
    (0x8A15_010C, false, "instalace byla zrušená (třeba odmítnutím dotazu na práva správce)"),
    (0x8A15_010D, false, "je nainstalovaná jiná verze téhož programu"),
    (0x8A15_010E, false, "je nainstalovaná novější verze"),
    (0x8A15_010F, false, "instalaci blokují zásady organizace"),
    (0x8A15_0110, false, "nepodařilo se nainstalovat závislosti balíčku"),
    (0x8A15_0111, false, "program právě používá jiná aplikace — zavři ji a zkus to znovu"),
];

/// Kódy Windows Installeru (a instalátorů, které je přebírají).
const MSI: &[(u32, bool, &str)] = &[
    // Inno Setup vrací 5 i tehdy, když instalaci někdo přerušil (nebo ji
    // zastavil běžící program) — samotné „přístup odepřen“ by lhalo.
    (5, false, "instalace byla přerušená, nebo chybí práva — zavři běžící program a zkus to znovu"),
    (1223, false, "dotaz na práva správce (UAC) byl odmítnutý"),
    (1602, false, "instalace byla zrušená"),
    (1603, false, "instalátor skončil vážnou chybou"),
    (1605, false, "tenhle program není nainstalovaný"),
    (1618, false, "právě probíhá jiná instalace — počkej, až doběhne, a zkus to znovu"),
    (1619, false, "instalační balíček nejde otevřít"),
    (1625, false, "instalaci blokují zásady systému"),
    (1638, false, "je nainstalovaná jiná verze téhož programu"),
    (1641, true, "hotovo, počítač se restartuje"),
    (3010, true, "hotovo, ale dokončí se až po restartu počítače"),
];

fn najdi(t: &[(u32, bool, &'static str)], k: u32) -> Option<(bool, &'static str)> {
    t.iter().find(|x| x.0 == k).map(|x| (x.1, x.2))
}

/// Kód tak, jak ho zná dokumentace: velké záporné číslo šestnáctkově.
pub(super) fn zapis_kodu(kod: i32) -> String {
    if (-65_535..=65_535).contains(&kod) {
        kod.to_string()
    } else {
        format!("0x{:08X}", kod as u32)
    }
}

/// Význam kódu. `uvnitr` = kód, který winget vypsal za instalátor
/// („Installer failed with exit code: 1618“) — sám winget vrací jen
/// obecné „instalátor selhal“ a důvod je právě v něm.
pub(super) fn vyznam(kod: Option<i32>, rodina: Rodina, uvnitr: Option<i32>) -> Vyznam {
    let Some(k) = kod else {
        return Vyznam {
            ok: false,
            text: None,
        };
    };
    if k == 0 {
        return Vyznam {
            ok: true,
            text: None,
        };
    }
    let u = k as u32;
    // Kódy winget a HRESULTy jsou jedinečné: platí, ať je vrátil kdokoli
    // (i řádek, který uživatel napsal sám přes cmd).
    if let Some((ok, t)) = najdi(WINGET, u) {
        let mut text = t.to_string();
        if let Some(i) = uvnitr.filter(|i| *i != 0 && *i != k) {
            let proc_ = vyznam(Some(i), Rodina::Instalator, None).text;
            text.push_str(&format!(" (vrátil {}", zapis_kodu(i)));
            if let Some(p) = proc_ {
                text.push_str(&format!(" — {p}"));
            }
            text.push(')');
        }
        return Vyznam {
            ok,
            text: Some(text),
        };
    }
    let t = |ok: bool, s: &str| Vyznam {
        ok,
        text: Some(s.to_string()),
    };
    match u {
        0x8013_1500 => {
            return t(
                false,
                "Visual Studio Installer skončil chybou — podrobnosti jsou v záznamech %TEMP%\\dd_*.log",
            )
        }
        0xC000_013A => return t(false, "příkaz byl přerušený"),
        0xC000_0005 => return t(false, "program spadl"),
        0xC000_0135 => return t(false, "programu chybí knihovna DLL, bez které se nespustí"),
        // Tady je to opravdu „přístup odepřen“ Windows, ne kód instalátoru.
        0x8007_0005 => return t(false, "přístup odepřen — chybí práva"),
        // MSI hlásí totéž i jako HRESULT (0x80070000 | kód).
        _ if u & 0xFFFF_0000 == 0x8007_0000 => {
            if let Some((ok, s)) = najdi(MSI, u & 0xFFFF) {
                return t(ok, s);
            }
        }
        _ => {}
    }
    if rodina != Rodina::Jiny {
        if let Some((ok, s)) = najdi(MSI, u) {
            return t(ok, s);
        }
    } else if u == 9009 {
        return t(false, "příkaz nebyl nalezen");
    }
    Vyznam {
        ok: false,
        text: None,
    }
}

/// Kód instalátoru z výpisu winget: „Installer failed with exit code:
/// 1618“, „Uninstall failed with exit code: 1“, česky „…ukončovacím
/// kódem: 1“.
pub(super) fn kod_instalatoru(radek: &str) -> Option<i32> {
    let m = radek.to_lowercase();
    let o_kodu = m.contains("exit code") || m.contains("ukončovací") || m.contains("návratov");
    let o_chybe = m.contains("fail") || m.contains("selh") || m.contains("chyb");
    if !(o_kodu && o_chybe) {
        return None;
    }
    let za = m.rsplit([':', ' ']).find(|s| !s.is_empty())?;
    let za = za.trim_end_matches(['.', ')']);
    match za.strip_prefix("0x") {
        Some(h) => u32::from_str_radix(h, 16).ok().map(|v| v as i32),
        None => za.parse::<i64>().ok().map(|v| v as i32),
    }
}

/// Vypadá řádek jako chyba? Na stderr píše průběh i úspěšný rustup,
/// git a cargo, takže samotný proud nerozhoduje; a winget naopak hlásí
/// selhání na stdout. Na stdout stačí jen jednoznačné tvary, na stderr
/// i obecná slova.
pub(super) fn je_chybovy_radek(stream: &str, radek: &str) -> bool {
    let m = radek.trim().to_lowercase();
    if m.is_empty() {
        return false;
    }
    // „npm warn …“, „warning: …“ — varování, i když v textu je „failed“.
    let varovani = ["npm warn", "warn", "warning", "varování", "info:", "debug"];
    if varovani.iter().any(|v| m.starts_with(v)) {
        return false;
    }
    // Souhrny bez chyb („0 errors“, „Build succeeded. 0 Error(s)“).
    for bez in ["0 error", "0 failed", "0 chyb", "no error", "without error", "bez chyb"] {
        if let Some(p) = m.find(bez) {
            // „10 errors“ obsahuje „0 error“ taky.
            if !m[..p].ends_with(|c: char| c.is_ascii_digit()) {
                return false;
            }
        }
    }
    const JISTE: &[&str] = &[
        "err!",
        "npm error",
        "0x8a15",
        "0x80131500",
        "err_require_esm",
        "failed with exit code",
        "installer failed",
        "uninstall failed",
        "traceback (most recent call last)",
        "panicked at",
        "cannot find module",
        "access is denied",
        "přístup byl odepřen",
        "odepřen přístup",
        "is not recognized as an internal",
        "není názvem vnitřního",
        "another installation is already in progress",
    ];
    if JISTE.iter().any(|v| m.contains(v)) || kod_instalatoru(radek).is_some_and(|k| k != 0) {
        return true;
    }
    const ZACATKY: &[&str] = &["error:", "error[", "error ", "fatal:", "chyba:", "err:", "[error]"];
    if ZACATKY.iter().any(|z| m.starts_with(z)) {
        return true;
    }
    if stream != "err" {
        return false;
    }
    if je_prubeh(&m) {
        return false;
    }
    // Dělí se jen mezerami a interpunkcí vět: „proc-macro-error“ nebo
    // „fix-login-error“ je jméno, ne zpráva o chybě.
    m.split(|c: char| c.is_whitespace() || ":,()[]!".contains(c)).any(|s| {
        let s = s.trim_matches(['.', ';', '\'', '"', '`']);
        matches!(
            s,
            "error" | "errors" | "failed" | "failure" | "fatal" | "chyba" | "chyby" | "denied"
                | "eperm" | "eacces" | "ebusy" | "enoent" | "eresolve"
        ) || s.starts_with("selhal")
            || s.starts_with("nepodařil")
    })
}

/// Průběh, který cargo, git a správci balíčků píšou na stderr: slovo
/// „error“ v něm bývá jméno balíčku nebo větve. Skutečné chyby servera
/// („remote: error: …“) se poznají podle začátku zprávy.
fn je_prubeh(m: &str) -> bool {
    if let Some(zbytek) = m.strip_prefix("remote:") {
        let z = zbytek.trim_start();
        return !["error", "fatal", "err:"].iter().any(|c| z.starts_with(c));
    }
    const SLOVESA: &[&str] = &[
        "compiling", "checking", "downloaded", "downloading", "installing", "installed",
        "updating", "fresh", "finished",
    ];
    let prvni = m.split_whitespace().next().unwrap_or("");
    SLOVESA.contains(&prvni) || m.starts_with("* [new") || m.contains(" -> ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kody_winget_a_msi_cesky() {
        let v = |k: u32, r| vyznam(Some(k as i32), r, None);
        assert!(vyznam(Some(0), Rodina::Winget, None).ok);
        assert!(!vyznam(None, Rodina::Winget, None).ok);
        // „Žádná použitelná aktualizace“ a „nutný restart“ nejsou chyby.
        let x = v(0x8A15_002B, Rodina::Winget);
        assert!(x.ok && x.text.unwrap().contains("aktuální"));
        assert!(v(0x8A15_0109, Rodina::Winget).ok);
        assert!(v(3010, Rodina::Instalator).ok);
        for k in [0x8A15_0102u32, 0x8A15_0101, 0x8A15_0103, 0x8A15_0014, 0x8A15_0006] {
            let x = v(k, Rodina::Winget);
            assert!(!x.ok && x.text.is_some(), "{k:X}");
        }
        assert!(v(1618, Rodina::Instalator).text.unwrap().contains("jiná instalace"));
        assert!(v(0x8007_0652, Rodina::Jiny).text.unwrap().contains("jiná instalace"));
        // 5 od instalátoru je i „přerušeno“, od Windows jen „odepřeno“.
        assert!(v(5, Rodina::Instalator).text.unwrap().contains("přerušená"));
        assert_eq!(
            v(0x8007_0005, Rodina::Jiny).text.unwrap(),
            "přístup odepřen — chybí práva"
        );
        // 1618 z cizího programu nic neznamená.
        assert_eq!(v(1618, Rodina::Jiny).text, None);
        assert!(v(0x8013_1500, Rodina::Instalator).text.unwrap().contains("dd_*.log"));
        // Kód instalátoru uvnitř wingetu řekne skutečný důvod.
        let x = vyznam(Some(0x8A15_0006u32 as i32), Rodina::Winget, Some(1618));
        let t = x.text.unwrap();
        assert!(t.contains("1618") && t.contains("jiná instalace"), "{t}");
        assert_eq!(zapis_kodu(0x8A15_0006u32 as i32), "0x8A150006");
        assert_eq!(zapis_kodu(-1), "-1");
    }

    #[test]
    fn kod_instalatoru_z_vypisu() {
        assert_eq!(kod_instalatoru("Installer failed with exit code: 1618"), Some(1618));
        assert_eq!(
            kod_instalatoru("Uninstall failed with exit code: 0x80070652"),
            Some(0x8007_0652u32 as i32)
        );
        assert_eq!(
            kod_instalatoru("Instalace selhala s ukončovacím kódem: 1"),
            Some(1)
        );
        assert_eq!(kod_instalatoru("Process finished with exit code 0"), None);
        assert_eq!(kod_instalatoru("Downloading 1618 kB"), None);
    }

    #[test]
    fn chybove_radky_podle_obsahu() {
        for (s, r) in [
            ("err", "npm ERR! code EPERM"),
            ("err", "error: could not compile `x`"),
            ("err", "fatal: not a git repository"),
            ("out", "Installer failed with exit code: 1"),
            ("out", "0x8a150102 : install in progress"),
            ("err", "Error [ERR_REQUIRE_ESM]: require() of ES Module"),
            ("err", "Přenos selhal"),
            ("err", "found 10 errors"),
            ("err", "remote: error: GH006: Protected branch update failed"),
            ("err", "The process failed."),
        ] {
            assert!(je_chybovy_radek(s, r), "{r}");
        }
        // Běžný průběh na stderr (rustup-init, git, cargo) chyba není.
        for (s, r) in [
            ("err", "info: downloading component 'rustc'"),
            ("err", "info: the failed toolchain will be retried"),
            ("err", "remote: Counting objects: 100% (12/12), done."),
            ("err", "    Finished `release` profile in 3.2s"),
            ("err", "npm WARN EBADENGINE Unsupported engine"),
            ("err", "warning: build failed, waiting for other jobs"),
            ("out", "Build succeeded. 0 Error(s)"),
            ("out", "testing error handling"),
            ("err", "   Compiling proc-macro-error v1.0.4"),
            ("err", " * [new branch]      fix-login-error -> origin/fix-login-error"),
            ("err", "Switched to branch 'fix-login-error'"),
            ("err", "remote: Resolving deltas: 100% (3/3), done."),
            ("err", ""),
        ] {
            assert!(!je_chybovy_radek(s, r), "{r}");
        }
    }
}
