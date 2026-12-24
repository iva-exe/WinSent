//! Kde databáze leží a jak se při startu otevře.
//!
//! Zásada: historie je přednější než přání i než start. Odpojený disk se
//! čeká, poškozený soubor jde stranou (nemaže se) a prázdná databáze se
//! nikdy nezaloží potichu — vždycky se řekne proč.

use std::path::{Path, PathBuf};
use std::time::Duration;

use win_sys::zamek;

/// Podsložka, do které se databáze stěhuje ve složce zvolené uživatelem.
/// Tu jde zamknout celou; složka, kterou zvolil, je jeho.
pub const PODSLOZKA: &str = "Winsent";

/// Zamkne datovou složku služby. Vrací hlášení do logu — volá se dřív,
/// než log existuje. Neúspěch start nezastaví.
pub fn zamkni_data() -> Vec<String> {
    let Ok(dir) = store::data_dir() else {
        return Vec::new();
    };
    let mut zpravy = Vec::new();
    for slozka in [dir.clone(), dir.join("logs")] {
        hlaseni(&slozka, zamek::zajisti_slozku(&slozka), &mut zpravy);
    }
    zpravy
}

fn hlaseni(co: &Path, v: std::io::Result<zamek::Vysledek>, zpravy: &mut Vec<String>) {
    match v {
        Ok(v) => {
            if v.prevzato > 0 {
                zpravy.push(format!("{}: převzato položek {}", co.display(), v.prevzato));
            }
            for p in v.odlozeno {
                zpravy.push(format!("{}: odloženo stranou", p.display()));
            }
            zpravy.extend(v.potize);
        }
        Err(e) => zpravy.push(format!("{} se nepodařilo zamknout: {e}", co.display())),
    }
}

/// Tatáž složka zapsaná jinak (velikost písmen, lomítko na konci)?
pub fn stejna(a: &Path, b: &Path) -> bool {
    let n = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
    n(a) == n(b)
}

/// Kam má databáze přijít podle přání. `ted` = kde leží teď, `vychozi` =
/// datová složka služby. Umístění, které se už používá, se nemění; nové
/// dostane chráněnou podsložku.
pub fn cilova_slozka(
    prani: &str,
    ted: &Path,
    vychozi: &Path,
    pevny: &dyn Fn(char) -> bool,
) -> Result<PathBuf, String> {
    let prani = prani.trim();
    if prani.is_empty() || stejna(Path::new(prani), vychozi) {
        return Ok(vychozi.to_path_buf());
    }
    if stejna(Path::new(prani), ted) {
        return Ok(ted.to_path_buf());
    }
    let p = crate::config::validate_db_dir(prani, pevny)?;
    // Historie už tam leží (starší verze ji dávala rovnou do zvolené
    // složky, nebo disk změnil písmeno) a jinde není: použije se.
    let ma = |s: &Path| s.join(store::DB_FILE).exists();
    if ma(&p) && !ma(&p.join(PODSLOZKA)) && !ma(ted) {
        return Ok(p);
    }
    let nase = p
        .file_name()
        .is_some_and(|j| j.eq_ignore_ascii_case(PODSLOZKA))
        && (zamek::je_zamcena(&p) || prazdna(&p));
    Ok(if nase { p } else { p.join(PODSLOZKA) })
}

/// Neexistuje, nebo v ní nic není?
fn prazdna(p: &Path) -> bool {
    match std::fs::read_dir(p) {
        Ok(mut rd) => rd.next().is_none(),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

/// Založí zamčenou podsložku pro nové umístění.
pub fn priprav_slozku(p: &Path) -> std::io::Result<()> {
    // Složka, kde databáze už je, může patřit uživateli i s jinými
    // soubory. Co z ní zamknout, rozhodne `zamkni_misto`.
    if p.join(store::DB_FILE).exists() {
        return Ok(());
    }
    if let Some(rodic) = p.parent() {
        std::fs::create_dir_all(rodic)?;
    }
    zamek::zajisti_slozku(p).map(|_| ())
}

/// Otevřená databáze a co o ní říct uživateli (prázdné = nic).
pub struct Otevrena {
    pub conn: store::Connection,
    pub cesta: PathBuf,
    pub duvod: String,
}

/// Z čeho se při otevírání vychází. Dotazy na systém jsou vyměnitelné
/// kvůli testům.
pub struct Zadani<'a> {
    pub vychozi: &'a Path,
    /// Kde databáze ležela naposledy.
    pub ted: &'a Path,
    /// `db_dir` z configu.
    pub prani: &'a str,
    /// Na odpojený disk se už nečeká (uživatel zvolil jiné místo).
    pub opustit: bool,
    pub pevny: &'a dyn Fn(char) -> bool,
    /// Je svazek téhle cesty připojený a odemčený?
    pub dostupny: &'a dyn Fn(&Path) -> bool,
    /// Zamykat práva (v testech ne — běží pod běžným účtem).
    pub zamykat: bool,
}

/// Je kořen svazku čitelný? Odpojený ani zamčený BitLocker není.
pub fn svazek_dostupny(p: &Path) -> bool {
    let koren: PathBuf = p.components().take(2).collect();
    std::fs::metadata(koren).is_ok()
}

/// Jeden pokus. `Err` = teď to nejde, zkusit později (text pro uživatele).
pub fn otevri(z: &Zadani) -> Result<Otevrena, String> {
    let mut duvod = String::new();
    // Stopa i config leží v datové složce, kam dřív mohl zapsat kdokoli.
    // Na síť by se služba hlásila účtem počítače.
    let mut ted = z.ted;
    if !stejna(ted, z.vychozi)
        && crate::config::validate_db_dir(&ted.to_string_lossy(), |_| true).is_err()
    {
        duvod = format!(
            "Databáze byla v {}, což není místní disk. Tam zůstala a Winsent používá výchozí umístění.",
            ted.display()
        );
        ted = z.vychozi;
    }
    let cil = match cilova_slozka(z.prani, ted, z.vychozi, z.pevny) {
        Ok(c) => c,
        Err(e) => {
            if duvod.is_empty() {
                duvod = e;
            }
            ted.to_path_buf()
        }
    };
    let ma_cil = !stejna(&cil, ted);
    let ted_db = ted.join(store::DB_FILE);

    let slozka = if z.opustit && ma_cil && !(z.dostupny)(ted) {
        if !cil.join(store::DB_FILE).exists() {
            duvod = format!("Disk s původní databází není připojený, historie zůstala v {}.", ted.display());
        }
        nova_slozka(z, &cil).map_err(|e| format!("{}: {e}", cil.display()))?;
        cil
    } else {
        if !(z.dostupny)(ted) {
            return Err(format!(
                "Disk s databází ({}) není připojený nebo je zamčený. Winsent na něj čeká.",
                ted.display()
            ));
        }
        let je = ted_db
            .try_exists()
            .map_err(|e| format!("Databáze {} není dostupná: {e}", ted_db.display()))?;
        if ma_cil && je {
            zamkni_misto(z, ted);
            let presun = nova_slozka(z, &cil)
                .map_err(|e| format!("{}: {e}", cil.display()))
                .and_then(|()| {
                    store::move_db(&ted_db, &cil.join(store::DB_FILE)).map_err(|e| e.to_string())
                });
            match presun {
                Ok(()) => {
                    tracing::info!(z = %ted.display(), na = %cil.display(), "databáze přesunuta");
                    cil
                }
                Err(e) => {
                    // Zůstává se tam, kde data jsou.
                    tracing::error!(error = %e, z = %ted.display(), na = %cil.display(), "přesun databáze selhal");
                    duvod = format!("Přesun databáze se nepovedl: {e}");
                    ted.to_path_buf()
                }
            }
        } else {
            let slozka = if ma_cil { cil } else { ted.to_path_buf() };
            // Mimo výchozí místo databáze být má. Když není (a nejde jen
            // o přesun, po kterém se nestihla zapsat stopa), založí se
            // nová — ale řekne se to.
            if !je && !stejna(ted, z.vychozi) && !slozka.join(store::DB_FILE).exists() {
                duvod = format!(
                    "Databáze v {} chybí, založila se nová. Jestli ji máš jinde, zastav službu a vrať ji zpátky.",
                    ted.display()
                );
            }
            if ma_cil {
                nova_slozka(z, &slozka).map_err(|e| format!("{}: {e}", slozka.display()))?;
            }
            slozka
        }
    };

    zamkni_misto(z, &slozka);
    let cesta = slozka.join(store::DB_FILE);
    let conn = match store::open(&cesta) {
        Ok(c) => c,
        Err(e) if store::je_poskozena(&e) => {
            // Jistota druhým pokusem: odkládat se smí jen opravdu vadná.
            std::thread::sleep(Duration::from_millis(500));
            match store::open(&cesta) {
                Ok(c) => c,
                Err(e) if store::je_poskozena(&e) => {
                    let stranou = store::odloz_poskozenou(&cesta).map_err(|e2| {
                        format!("Databáze je poškozená ({e}) a nejde odložit: {e2}")
                    })?;
                    tracing::error!(error = %e, stranou = %stranou.display(), "databáze je poškozená, zakládá se nová");
                    duvod = format!(
                        "Databáze byla poškozená, založila se nová. Původní je v {}.",
                        stranou.display()
                    );
                    store::open(&cesta).map_err(|e| e.to_string())?
                }
                Err(e) => return Err(e.to_string()),
            }
        }
        Err(e) => return Err(format!("Databázi {} nejde otevřít: {e}", cesta.display())),
    };
    // Otevřením vznikly `-wal` a `-shm` s právy složky.
    zamkni_misto(z, &slozka);
    if duvod.is_empty() {
        if let Some((odkaz, cil)) = odlozeny_odkaz(&slozka) {
            duvod = format!(
                "Databáze ležela přes odkaz do {}. Odkazy Winsent z bezpečnostních důvodů nesleduje, \
                 starší historie zůstala tam. Až ji nebudeš potřebovat, smaž odkaz {}.",
                cil.display(),
                odkaz.display()
            );
        }
    }
    Ok(Otevrena { conn, cesta, duvod })
}

/// Odkaz, který při zamykání šel stranou: místo složky s databází, nebo
/// místo ní samé. Vrací ho i s cílem; na cíl se nesahá.
fn odlozeny_odkaz(slozka: &Path) -> Option<(PathBuf, PathBuf)> {
    let najdi = |kde: &Path, jmeno: &str| {
        let predpona = format!("{jmeno}.{}-", zamek::STRANOU).to_lowercase();
        std::fs::read_dir(kde).ok()?.flatten().find_map(|e| {
            let sedi = e.file_name().to_string_lossy().to_lowercase().starts_with(&predpona);
            let cil = sedi.then(|| std::fs::read_link(e.path()).ok()).flatten()?;
            Some((e.path(), cil))
        })
    };
    najdi(slozka, store::DB_FILE)
        .or_else(|| najdi(slozka.parent()?, &slozka.file_name()?.to_string_lossy()))
}

fn nova_slozka(z: &Zadani, p: &Path) -> std::io::Result<()> {
    if !z.zamykat || stejna(p, z.vychozi) {
        return std::fs::create_dir_all(p);
    }
    priprav_slozku(p)
}

/// Zamkne umístění databáze: svoji podsložku celou, ve složce uživatele
/// jen soubory databáze. Výchozí místo je zamčené od startu.
fn zamkni_misto(z: &Zadani, slozka: &Path) {
    if !z.zamykat || stejna(slozka, z.vychozi) || !slozka.exists() {
        return;
    }
    let nase = slozka
        .file_name()
        .is_some_and(|j| j.eq_ignore_ascii_case(PODSLOZKA))
        && jen_databaze(slozka);
    let v = if nase {
        zamek::zajisti_slozku(slozka)
    } else {
        zamek::zajisti_databazi(&slozka.join(store::DB_FILE))
    };
    let mut zpravy = Vec::new();
    hlaseni(slozka, v, &mut zpravy);
    for m in zpravy {
        tracing::warn!("umístění databáze: {m}");
    }
}

/// Leží ve složce jen soubory databáze (a co z ní šlo stranou)?
fn jen_databaze(slozka: &Path) -> bool {
    std::fs::read_dir(slozka).is_ok_and(|rd| {
        rd.flatten().all(|e| {
            e.file_name()
                .to_string_lossy()
                .to_ascii_lowercase()
                .starts_with(store::DB_FILE)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(jmeno: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("winsent-uloziste-{jmeno}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("dočasná složka");
        d
    }

    fn zadani<'a>(vychozi: &'a Path, ted: &'a Path, prani: &'a str) -> Zadani<'a> {
        Zadani {
            vychozi,
            ted,
            prani,
            opustit: false,
            pevny: &|_| true,
            dostupny: &|_| true,
            zamykat: false,
        }
    }

    fn zapis(slozka: &Path) {
        std::fs::create_dir_all(slozka).unwrap();
        let c = store::open(&slozka.join(store::DB_FILE)).unwrap();
        store::meta_set(&c, "znacka", "moje").unwrap();
    }

    fn znacka(o: &Otevrena) -> Option<String> {
        store::meta_get(&o.conn, "znacka")
    }

    #[test]
    fn cil_podle_prani() {
        let d = temp("cil");
        let (vychozi, stare) = (d.join("vychozi"), d.join("Stare"));
        let cil = |prani: &str, ted: &Path| cilova_slozka(prani, ted, &vychozi, &|l| l != 'Z');
        assert_eq!(cil("", &stare).unwrap(), vychozi);
        // Používané umístění se nemění, ani jinak zapsané.
        let jinak = format!("{}\\", stare.display()).to_uppercase();
        assert_eq!(cil(&jinak, &stare).unwrap(), stare);
        // Nové dostane podsložku — jednou.
        let nove = d.join("Nove");
        let s = nove.join(PODSLOZKA);
        assert_eq!(cil(&nove.to_string_lossy(), &vychozi).unwrap(), s);
        assert_eq!(cil(&s.to_string_lossy(), &vychozi).unwrap(), s);
        // Cizí složka Winsent s obsahem se nezabírá.
        std::fs::create_dir_all(&s).unwrap();
        std::fs::write(s.join("fotka.jpg"), b"x").unwrap();
        assert_eq!(cil(&s.to_string_lossy(), &vychozi).unwrap(), s.join(PODSLOZKA));
        assert!(cil(r"\\server\x", &vychozi).is_err());
        assert!(cil(r"Z:\x", &vychozi).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn presun_tam_i_zpatky_nese_historii() {
        let d = temp("presun");
        let (vychozi, jinam) = (d.join("vychozi"), d.join("jinam"));
        zapis(&vychozi);
        let prani = jinam.to_string_lossy().into_owned();
        let o = otevri(&zadani(&vychozi, &vychozi, &prani)).ok().expect("přesun");
        assert_eq!(o.cesta, jinam.join(PODSLOZKA).join(store::DB_FILE));
        assert_eq!(znacka(&o).as_deref(), Some("moje"));
        assert_eq!(o.duvod, "");
        let ted = o.cesta.parent().unwrap().to_path_buf();
        drop(o);
        // Stopa se nestihla zapsat: historie se najde na novém místě.
        let o = otevri(&zadani(&vychozi, &vychozi, &prani)).ok().expect("znovu");
        assert_eq!(znacka(&o).as_deref(), Some("moje"));
        assert_eq!(o.duvod, "");
        drop(o);
        let o = otevri(&zadani(&vychozi, &ted, "")).ok().expect("zpátky");
        assert_eq!(o.cesta, vychozi.join(store::DB_FILE));
        assert_eq!(znacka(&o).as_deref(), Some("moje"));
        drop(o);
        let _ = std::fs::remove_dir_all(&d);
    }

    // Umístění z dřívějška (bez podsložky) funguje dál beze změny.
    #[test]
    fn stare_umisteni_zustava() {
        let d = temp("stare");
        let (vychozi, stare) = (d.join("vychozi"), d.join("Data"));
        zapis(&stare);
        let o = otevri(&zadani(&vychozi, &stare, &stare.to_string_lossy())).ok().unwrap();
        assert_eq!(o.cesta, stare.join(store::DB_FILE));
        assert_eq!(znacka(&o).as_deref(), Some("moje"));
        assert_eq!(o.duvod, "");
        drop(o);
        let _ = std::fs::remove_dir_all(&d);
    }

    // Odpojený disk: čeká se a nikde nevznikne prázdná databáze, ani když
    // si uživatel mezitím přál jinam. Až když sám zvolí jiné místo.
    #[test]
    fn odpojeny_disk_se_ceka() {
        let d = temp("odpojeny");
        let (vychozi, disk) = (d.join("vychozi"), d.join("disk"));
        let mut z = zadani(&vychozi, &disk, "");
        z.dostupny = &|p| !p.ends_with("disk");
        let e = otevri(&z).err().expect("má se čekat");
        assert!(e.contains("není připojený"), "{e}");
        assert!(!vychozi.exists() && !disk.exists());
        z.opustit = true;
        let o = otevri(&z).ok().expect("uživatel zvolil jiné místo");
        assert_eq!(o.cesta, vychozi.join(store::DB_FILE));
        assert!(o.duvod.contains("historie zůstala"));
        drop(o);
        let _ = std::fs::remove_dir_all(&d);
    }

    // Historie v umístění ze starší verze se najde, i když se ztratila
    // stopa nebo disk změnil písmeno — a nezaloží se vedle prázdná.
    #[test]
    fn historie_ve_zvolene_slozce_se_pouzije() {
        let d = temp("nalezena");
        let (vychozi, data) = (d.join("vychozi"), d.join("Data"));
        zapis(&data);
        let prani = data.to_string_lossy().into_owned();
        let o = otevri(&zadani(&vychozi, &vychozi, &prani)).ok().expect("bez stopy");
        assert_eq!(o.cesta, data.join(store::DB_FILE));
        assert_eq!((znacka(&o).as_deref(), o.duvod.as_str()), (Some("moje"), ""));
        drop(o);
        let pryc = d.join("pryc");
        let mut z = zadani(&vychozi, &pryc, &prani);
        z.dostupny = &|p| !p.ends_with("pryc");
        z.opustit = true;
        let o = otevri(&z).ok().expect("jiné písmeno");
        assert_eq!((znacka(&o).as_deref(), o.duvod.as_str()), (Some("moje"), ""));
        drop(o);
        // Má-li historii i současné místo, stěhuje se jako dřív.
        zapis(&vychozi);
        assert_eq!(cilova_slozka(&prani, &vychozi, &vychozi, &|_| true).unwrap(), data.join(PODSLOZKA));
        // Cizí soubory vedle databáze se nezamykají.
        assert!(priprav_slozku(&data).is_ok() && !zamek::je_zamcena(&data));
        let _ = std::fs::remove_dir_all(&d);
    }

    // Složka přes odkaz jde stranou; proč je historie prázdná, se řekne.
    #[test]
    fn odlozeny_odkaz_se_ohlasi() {
        let d = temp("odkaz");
        let (vychozi, cil) = (d.join("vychozi"), d.join("cil"));
        std::fs::create_dir_all(&cil).unwrap();
        let odkaz = d.join(format!("vychozi.{}-1", zamek::STRANOU));
        let ok = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([&odkaz, &cil])
            .output()
            .is_ok_and(|o| o.status.success());
        let o = otevri(&zadani(&vychozi, &vychozi, "")).ok().unwrap();
        if ok {
            assert!(o.duvod.contains("cil") && o.duvod.contains("odlozeno-1"), "{}", o.duvod);
        }
        drop(o);
        let _ = std::fs::remove_dir(&odkaz);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn chybejici_databaze_se_nezalozi_potichu() {
        let d = temp("chybi");
        let (vychozi, jinde) = (d.join("vychozi"), d.join("jinde"));
        let o = otevri(&zadani(&vychozi, &jinde, &jinde.to_string_lossy())).ok().unwrap();
        assert!(o.duvod.contains("chybí"), "{}", o.duvod);
        drop(o);
        // První start na výchozím místě není důvod k hlášení.
        let o = otevri(&zadani(&vychozi, &vychozi, "")).ok().unwrap();
        assert_eq!(o.duvod, "");
        drop(o);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn poskozena_jde_stranou_a_vada_v_prani_nevadi() {
        let d = temp("poskozena");
        let vychozi = d.join("vychozi");
        std::fs::create_dir_all(&vychozi).unwrap();
        std::fs::write(vychozi.join(store::DB_FILE), vec![0x5A; 8192]).unwrap();
        let o = otevri(&zadani(&vychozi, &vychozi, "")).ok().expect("nová");
        assert!(o.duvod.contains("poškozená"), "{}", o.duvod);
        store::meta_set(&o.conn, "znacka", "moje").unwrap();
        drop(o);
        let odlozene = std::fs::read_dir(&vychozi)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains("poskozena"))
            .count();
        assert_eq!(odlozene, 1);
        // Podstrčená síťová cesta v configu i ve stopě: zůstává se doma.
        for ted in [vychozi.clone(), PathBuf::from(r"\\server\x")] {
            let o = otevri(&zadani(&vychozi, &ted, r"\\server\x")).ok().unwrap();
            assert_eq!(o.cesta, vychozi.join(store::DB_FILE));
            assert_eq!(znacka(&o).as_deref(), Some("moje"));
            assert!(!o.duvod.is_empty());
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
