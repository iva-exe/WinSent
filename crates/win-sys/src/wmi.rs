//! Minimální WMI klient (IWbemLocator → IWbemServices → ExecQuery).
//!
//! WMI je pomalé a umí se zaseknout, proto platí dvě pravidla ze SPEC
//! kap. 15.1: **jednorázově, nikdy v sekundovém cyklu**, a volající si
//! výsledek cachuje. Používá se jen tam, kde jiná cesta není — třeba
//! teplota z ACPI, kterou Win32 API nenabízí.
//!
//! Vrací prosté řetězce a čísla; složitější typy tenhle modul neumí
//! a ani nemá — kdo potřebuje víc, ať si napíše vlastní volání.

use std::collections::HashMap;

use windows::core::{BSTR, PCWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeSecurity, CoSetProxyBlanket, CLSCTX_INPROC_SERVER, EOAC_NONE,
    RPC_C_AUTHN_LEVEL_DEFAULT, RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Variant::{VariantChangeType, VARIANT, VT_BSTR, VT_R8};
use windows::Win32::System::Wmi::{
    IWbemClassObject, IWbemLocator, WbemLocator, WBEM_FLAG_FORWARD_ONLY,
    WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_INFINITE,
};

/// Jeden řádek výsledku: název vlastnosti → hodnota jako text.
/// Čísla se drží textem záměrně — volající ví, co čeká, a parsuje si
/// to sám; univerzální typ pro VARIANT by tady byl jen na obtíž.
pub type Row = HashMap<String, String>;

/// Přeloží WMI boolean na `bool`.
///
/// VARIANT typu VT_BOOL nese pravdu jako −1 (všechny bity), ne jako 1,
/// a převod na text z toho udělá „-1". Porovnání s „true" tedy nikdy
/// nesedlo: TPM se hlásilo jako vypnuté a Defender jako bez ochrany
/// v reálném čase, přestože obojí bylo zapnuté. Naměřeno sondou
/// `wmibool` — `Win32_DiskPartition.Bootable` vrací přesně „-1" a „0".
///
/// Bere i „1"/„true"/„True", kdyby se poskytovatel zachoval jinak.
pub fn truthy(v: &str) -> bool {
    let t = v.trim();
    t == "-1" || t == "1" || t.eq_ignore_ascii_case("true")
}

/// Boolean z řádku. `None` = vlastnost tam není, což NENÍ „ne" —
/// volající má rozlišit „vypnuto" od „nevíme".
pub fn flag(row: &Row, name: &str) -> Option<bool> {
    row.get(name).map(|v| truthy(v))
}

/// Spustí WQL dotaz v daném jmenném prostoru (např. `root\WMI`).
///
/// Vrací prázdný seznam, když jmenný prostor neexistuje — to je běžný,
/// očekávaný stav (třeba třída, kterou stroj nemá), ne chyba.
/// COM musí být na vlákně inicializované (`wic::init_com_for_thread`).
pub fn query(namespace: &str, wql: &str, props: &[&str]) -> Vec<Row> {
    // SAFETY: COM objekty se drží jen po dobu volání; řetězce jako BSTR
    // žijí déle než volání, které je používá.
    unsafe {
        let Ok(locator) =
            CoCreateInstance::<_, IWbemLocator>(&WbemLocator, None, CLSCTX_INPROC_SERVER)
        else {
            return Vec::new();
        };
        // Bez nastavené bezpečnosti WMI odmítne proxy. Když už proces COM
        // použil jinak, je pozdě (RPC_E_TOO_LATE) a platí výchozí úroveň,
        // na kterou root\CIMV2 tiše vrací prázdno — proto ještě `opravni`.
        let _ = CoInitializeSecurity(
            None,
            -1,
            None,
            None,
            RPC_C_AUTHN_LEVEL_DEFAULT,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
            None,
        );
        let Ok(svc) = locator.ConnectServer(
            &BSTR::from(namespace),
            &BSTR::new(),
            &BSTR::new(),
            &BSTR::new(),
            0,
            &BSTR::new(),
            None,
        ) else {
            return Vec::new();
        };
        opravni(&svc);
        let Ok(en) = svc.ExecQuery(
            &BSTR::from("WQL"),
            &BSTR::from(wql),
            // FORWARD_ONLY + RETURN_IMMEDIATELY = semi-synchronní režim,
            // kterým se WMI dotazy dělají, aby nedržely paměť.
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        ) else {
            return Vec::new();
        };

        opravni(&en);

        let mut rows = Vec::new();
        loop {
            let mut obj: [Option<IWbemClassObject>; 1] = [None];
            let mut got = 0u32;
            if en.Next(WBEM_INFINITE, &mut obj, &mut got).is_err() || got == 0 {
                break;
            }
            let Some(obj) = obj[0].take() else { break };
            let mut row = Row::new();
            for p in props {
                if let Some(v) = get_prop(&obj, p) {
                    row.insert((*p).to_string(), v);
                }
            }
            if !row.is_empty() {
                rows.push(row);
            }
        }
        rows
    }
}

/// Dovolí WMI jednat naším jménem jen na tomhle spojení, bez ohledu na
/// to, jak má COM nastavený zbytek procesu. Platí pro předaný ukazatel,
/// takže se nesmí přetypovat přes `cast` — to by dalo jiný.
/// # Safety
/// COM musí být na vlákně inicializované.
unsafe fn opravni(spojeni: impl windows::core::Param<windows::core::IUnknown>) {
    const AUTHN_WINNT: u32 = 10;
    const AUTHZ_NONE: u32 = 0;
    let _ = CoSetProxyBlanket(
        spojeni,
        AUTHN_WINNT,
        AUTHZ_NONE,
        None,
        RPC_C_AUTHN_LEVEL_DEFAULT,
        RPC_C_IMP_LEVEL_IMPERSONATE,
        None,
        EOAC_NONE,
    );
}

/// Vlastnost jako text. Čísla projdou přes VT_R8, ať se nemusí řešit
/// každý celočíselný podtyp zvlášť.
/// # Safety
/// `obj` musí být platný WMI objekt z právě probíhající enumerace.
unsafe fn get_prop(obj: &IWbemClassObject, name: &str) -> Option<String> {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut val = VARIANT::default();
    obj.Get(PCWSTR(wide.as_ptr()), 0, &mut val, None, None)
        .ok()?;
    // Nejdřív text (názvy, verze), pak číslo (teploty, kapacity).
    let mut as_str = VARIANT::default();
    if VariantChangeType(&mut as_str, &val, Default::default(), VT_BSTR).is_ok() {
        // BSTR ve VARIANTu vlastní VARIANT — jen ho přečteme, uvolní
        // ho Drop VARIANTu, ne my.
        let s = as_str.Anonymous.Anonymous.Anonymous.bstrVal.to_string();
        if !s.is_empty() {
            return Some(s);
        }
    }
    let mut as_num = VARIANT::default();
    if VariantChangeType(&mut as_num, &val, Default::default(), VT_R8).is_ok() {
        return Some(as_num.Anonymous.Anonymous.Anonymous.dblVal.to_string());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    // Neexistující jmenný prostor je normální stav, ne pád.
    #[test]
    fn missing_namespace_is_empty_not_panic() {
        crate::wic::init_com_for_thread();
        let rows = query(
            r"root\RozhodneNeexistuje",
            "SELECT * FROM Cokoliv",
            &["Name"],
        );
        assert!(rows.is_empty());
    }

    // Proces, který COM použil dřív jinak (služba), dostane jen výchozí
    // oprávnění a root\CIMV2 mu bez `opravni` vrátí prázdno.
    #[test]
    fn cte_i_po_jinem_pouziti_com() {
        crate::wic::init_com_for_thread();
        let _ = crate::tasksched::startup_tasks();
        assert_eq!(query(r"root\CIMV2", "SELECT Caption FROM Win32_OperatingSystem", &["Caption"]).len(), 1);
    }

    // root\CIMV2 má každý Windows — dotaz musí něco vrátit.
    #[test]
    fn cimv2_os_query_returns_caption() {
        crate::wic::init_com_for_thread();
        let rows = query(
            r"root\CIMV2",
            "SELECT Caption FROM Win32_OperatingSystem",
            &["Caption"],
        );
        assert_eq!(rows.len(), 1);
        assert!(rows[0]["Caption"].to_lowercase().contains("windows"));
    }
}
