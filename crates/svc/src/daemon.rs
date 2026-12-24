//! Jádro démona — společné pro oba režimy (--service i --console).
//!
//! v0 skládá: kontrolu integrity, config s hot-reloadem, SQLite store
//! s retenční smyčkou, IPC server a heartbeat „žiju“ 1×/s.

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

/// Kdy naposledy dopadl zápis inventáře do DB (unix, 0 = zatím nikdy)
/// a jestli sken zrovna běží. Sken trvá přes 20 s; bez tohohle signálu
/// by „Obnovit" v UI jen mlčelo a seznam by se změnil až někdy potom.
/// Jeden démon = jeden proces, proto stačí statické proměnné.
static INV_WRITTEN_TS: AtomicI64 = AtomicI64::new(0);
static INV_SCANNING: AtomicBool = AtomicBool::new(false);

use core_types::config::Config;
use core_types::ipc::{Request, Response, PROTOCOL_VERSION};
use core_types::proc::{ProcRow, SystemSnapshot};

/// Chyby startu démona. Za běhu se chyby logují a jednotlivé části se
/// restartují/degradují, ale start musí být buď celý, nebo žádný.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("store: {0}")]
    Store(#[from] store::Error),
    #[error("config: {0}")]
    Config(#[from] crate::config::Error),
    #[error("nelze spustit vlákno: {0}")]
    Thread(#[from] std::io::Error),
    #[error("ipc: {0}")]
    Ipc(#[from] ipc::Error),
    #[error("collector-proc: {0}")]
    Collector(#[from] collector_proc::Error),
}

/// Poslední vzorek sampleru sdílený s IPC handlerem.
#[derive(Default)]
struct LiveSample {
    procs: Vec<ProcRow>,
    system: SystemSnapshot,
    /// Kdy dorazil poslední povedený vzorek (unix; 0 = ani jeden).
    /// Bez tohohle nejde na dálku odlišit „sampler zatím nestihl
    /// první vzorek" od „sampler nefunguje a nikdy nic nedá".
    last_ts: i64,
    /// Co ze sběru na tomhle stroji nefunguje.
    degraded: Vec<(String, String)>,
}

/// Stav auto-indexace a úklidové analýzy (v4E) sdílený s IPC.
#[derive(Default)]
struct CleanupState {
    /// (svazek, záznamů zatím, hotovo).
    indexing: Vec<(char, u64, bool, Option<String>)>,
    running: bool,
    report: Option<core_types::proc::CleanupReport>,
}
/// Mapa MFT indexů podle písmene svazku.
///
/// Hodnotou je Arc, ne index sám: díky tomu se dá vložit do mapy hned
/// po stavbě a zároveň si ho nechat pro úklidovou analýzu, aniž by se
/// přes ni musel držet zámek mapy (ta analýza běží desítky sekund
/// a hledání by po tu dobu čekalo).
type FsIndexes =
    Arc<std::sync::Mutex<std::collections::HashMap<char, (Arc<fs_index::VolumeIndex>, Instant)>>>;

type CleanupShared = Arc<std::sync::Mutex<CleanupState>>;

/// Svazky, pro které zrovna běží obnova na pozadí.
type Obnovovane = Arc<std::sync::Mutex<std::collections::HashSet<char>>>;

/// Zajistí, že je index svazku v paměti, a vrátí ho.
///
/// Pořadí je schválně tohle: co je v paměti → uložený index z disku →
/// stavba z MFT. Uložený index se čte ve stovkách milisekund, stavba
/// trvá sekundy (naměřeno 8,1 s pro systémový svazek). Právě tudy
/// chodí hledání ve chvíli, kdy janitor index po nečinnosti uvolnil.
///
/// Uložený index je ale STAV K OKAMŽIKU ULOŽENÍ. Kdyby se používal
/// bez dalšího, hledání by po prvním uvolnění zamrzlo na tom, jak disk
/// vypadal při startu služby, a nové soubory by nenašlo NIKDY — na
/// stroji, který se nerestartuje, přibývá deset tisíc záznamů denně.
/// Proto se starý snímek použije na okamžitou odpověď a zároveň si
/// řekne o čerstvou stavbu na pozadí; do vteřin je index aktuální,
/// aniž by na to kdokoli čekal.
///
/// Zámek stavby slévá souběžné požadavky: UI se ptá na všechny svazky
/// naráz a při psaní i několikrát za sebou. Ukládání na disk se dělá
/// AŽ po jeho uvolnění — `sync_all` přes 116 MB drží stovky milisekund
/// a po tu dobu by za zámkem stála všechna ostatní hledání.
fn zajisti_index(
    fs_idx: &FsIndexes,
    stavba: &Arc<std::sync::Mutex<()>>,
    cleanup: &CleanupShared,
    obnovovane: &Obnovovane,
    letter: char,
) -> Result<Arc<fs_index::VolumeIndex>, String> {
    // Index načtený po startu ze starého snímku: odpovědět z něj hned,
    // ale teď, když ho někdo opravdu chce, ho i obnovit.
    if NEOVERENE.lock().expect("neoverene lock").remove(&letter) {
        obnov_na_pozadi(fs_idx, cleanup, obnovovane, letter);
    }
    if let Some(idx) = fs_idx
        .lock()
        .expect("fs index lock")
        .get_mut(&letter)
        .map(|(idx, last)| {
            *last = Instant::now();
            Arc::clone(idx)
        })
    {
        return Ok(idx);
    }

    let t0 = Instant::now();
    let (idx, odkud, ulozit, zastaraly) = {
        let _drzim = stavba.lock().expect("fs build lock");
        // Mezitím ho mohl obstarat někdo jiný, kdo čekal na týž zámek.
        if let Some(idx) = fs_idx
            .lock()
            .expect("fs index lock")
            .get(&letter)
            .map(|(idx, _)| Arc::clone(idx))
        {
            return Ok(idx);
        }
        match fs_index::snapshot::nacti(letter) {
            Some((idx, ulozeno)) => {
                // Čerstvost podle posledního OVĚŘENÍ, ne jen uložení —
                // viz OVERENO.
                let overeno = OVERENO
                    .lock()
                    .expect("overeno lock")
                    .get(&letter)
                    .copied()
                    .unwrap_or(0);
                let stari = (unix_now() as u64).saturating_sub(ulozeno.max(overeno));
                (idx, "uložený", false, stari > fs_index::snapshot::CERSTVOST_S)
            }
            None => {
                // Nepoužitelný snímek nemá cenu držet — příště by se
                // na něm ztratil čas znovu.
                fs_index::snapshot::zahod(letter);
                match fs_index::VolumeIndex::build(letter) {
                    Ok(idx) => (idx, "z MFT", true, false),
                    Err(e) => return Err(format!("index svazku nejde postavit: {e}")),
                }
            }
        }
    };

    let entries = idx.len() as u64;
    let idx = Arc::new(idx);
    fs_idx
        .lock()
        .expect("fs index lock")
        .insert(letter, (Arc::clone(&idx), Instant::now()));
    if let Ok(mut c) = cleanup.lock() {
        if let Some(e) = c.indexing.iter_mut().find(|e| e.0 == letter) {
            *e = (letter, entries, true, None);
        }
    }
    tracing::info!(
        volume = %letter,
        entries,
        odkud,
        ms = t0.elapsed().as_millis() as u64,
        "index připraven"
    );
    if ulozit {
        uloz_index(&idx, letter);
    }
    if zastaraly {
        obnov_na_pozadi(fs_idx, cleanup, obnovovane, letter);
    }
    Ok(idx)
}

/// Kdy obnova z MFT naposledy potvrdila, že uložený snímek svazku
/// odpovídá disku (unix s), i když se kvůli tomu neukládal.
///
/// Snímek starší než CERSTVOST_S (15 min) spouští obnovu, ale uloží se
/// beze změny nejvýš jednou za hodinu (rozpočet zápisů). Razítko
/// v souboru tak mezi 15. a 60. minutou zůstávalo staré a každé načtení
/// po uvolnění janitorem pustilo novou plnou stavbu z MFT — sekundy
/// I/O a stovky MB paměti za nic, přesně to, čemu hodinové uložení
/// mělo zabránit. Paměť stačí: po restartu služby jedna obnova navíc
/// nevadí.
static OVERENO: std::sync::Mutex<std::collections::BTreeMap<char, u64>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Svazky, jejichž index v paměti je starý snímek a po startu se
/// neobnovil, protože o hledání zatím nikdo nestál.
static NEOVERENE: std::sync::Mutex<std::collections::BTreeSet<char>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

/// Jak dlouho platí uložený rozbor disků (duplicity, největší složky).
/// Dřív se počítal po každém startu: celý strom disku, minuty práce,
/// a to i několikrát za den.
const ROZBOR_PLATI_S: i64 = 24 * 3600;
/// První bajt souboru s rozborem. Zvednout při změně `CleanupReport`.
const ROZBOR_VERZE: u8 = 1;

fn uloz_rozbor(r: &core_types::proc::CleanupReport) {
    let mut data = vec![ROZBOR_VERZE];
    let hotovo = postcard::to_stdvec(r)
        .map_err(|e| e.to_string())
        .and_then(|d| {
            data.extend(d);
            fs_index::snapshot::uloz_rozbor(&data).map_err(|e| e.to_string())
        });
    if let Err(e) = hotovo {
        tracing::warn!(error = %e, "rozbor disků se nepodařilo uložit");
    }
}

fn nacti_rozbor() -> Option<core_types::proc::CleanupReport> {
    rozbal_rozbor(&fs_index::snapshot::nacti_rozbor()?)
}

fn rozbal_rozbor(data: &[u8]) -> Option<core_types::proc::CleanupReport> {
    let (&ROZBOR_VERZE, telo) = data.split_first()? else {
        return None;
    };
    postcard::from_bytes(telo).ok()
}

/// Platí rozbor ještě? Čas z budoucnosti (přestavené hodiny) ne.
fn rozbor_plati(hotovo: i64, ted: i64) -> bool {
    (0..ROZBOR_PLATI_S).contains(&(ted - hotovo))
}

/// Obnovy na pozadí běží po jedné — každá čte celou MFT a drží
/// stovky MB. Vlastní zámek, ne zámek stavby: ten bere i hledání při
/// načítání uloženého snímku, takže obnova jednoho svazku (8 s, na
/// BELOW_NORMAL pod hrou i déle) dřív zdržela hledání na všech
/// ostatních svazcích, které janitor mezitím uvolnil.
static OBNOVA: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Uloží index, ale jen když se od toho uloženého liší.
///
/// Přestavba na pozadí často skončí prakticky stejným souborem —
/// naměřeno, že datový svazek dal pětkrát po sobě bajtově identických
/// 25 MB a systémový se mezi dvěma stavbami změnil o dvě setiny
/// procenta záznamů. Zapisovat to pokaždé znamená stovky megabajtů
/// denně za nic; rozpočet nástroje je přitom 250 MB/den na všechno.
///
/// Jenže „liší se“ znamenalo „liší se v počtu záznamů o jediný“ — a na
/// systémovém svazku se počet mění pořád (temp, prohlížeč, logy). Každá
/// přestavba tak přepsala celých ~140 MB snímku C: a log ukázal až
/// 2,3 GB zápisu za den jen na tohle. Snímek přitom slouží jen k tomu,
/// aby hledání po startu fungovalo hned; po načtení se stejně hned
/// obnoví z MFT. Stačí, když je „zhruba aktuální“: přepisuje se při
/// změně nad 1 % záznamů (instalace hry, smazání velké složky) nebo
/// jednou za 12 hodin. Mezitím se jen zapamatuje, že ho přestavba
/// ověřila (OVERENO), aby každé otevření lišty nespouštělo další.
fn uloz_pokud_se_zmenil(idx: &fs_index::VolumeIndex, letter: char) {
    let v_souboru = fs_index::snapshot::pocet_v_souboru(letter);
    if !snimek_je_zastaraly(v_souboru, idx.len() as u64, fs_index::snapshot::stari_s(letter)) {
        tracing::debug!(volume = %letter, "index se změnil málo, neukládá se");
        // Za ověřený (= obsahově aktuální) se snímek smí prohlásit jen
        // při shodném počtu záznamů. Při drobném rozdílu je starší než
        // to, co přestavba právě viděla: kdyby se označil, janitor by
        // čerstvý index z paměti uvolnil a další hledání by běželo nad
        // starým snímkem bez obnovy (soubor stažený před hodinou by se
        // nenašel). Neoznačený snímek se při načtení prostě znovu obnoví
        // z MFT — to je čtení, ne zápis.
        if v_souboru == Some(idx.len() as u64) {
            OVERENO
                .lock()
                .expect("overeno lock")
                .insert(letter, unix_now() as u64);
        }
        return;
    }
    uloz_index(idx, letter);
}

/// Nejdéle, co smí uložený snímek indexu zůstat nepřepsaný.
const SNIMEK_MAX_STARI_S: u64 = 12 * 3600;
/// Jaká část záznamů se musí změnit, aby se snímek přepsal dřív.
const SNIMEK_ZMENA: f64 = 0.01;

/// Má se snímek přepsat? `v_souboru`/`stari_s` = None znamená, že žádný
/// použitelný není — pak vždy.
fn snimek_je_zastaraly(v_souboru: Option<u64>, ted: u64, stari_s: Option<u64>) -> bool {
    let (Some(n), Some(stari)) = (v_souboru, stari_s) else {
        return true;
    };
    if stari >= SNIMEK_MAX_STARI_S {
        return true;
    }
    let rozdil = n.abs_diff(ted) as f64;
    rozdil > n.max(1) as f64 * SNIMEK_ZMENA
}

/// Uloží index a případné selhání jen ohlásí — bez uloženého indexu
/// aplikace funguje, jen pomaleji.
fn uloz_index(idx: &fs_index::VolumeIndex, letter: char) {
    let t0 = Instant::now();
    match fs_index::snapshot::uloz(idx) {
        Ok(p) => tracing::info!(
            volume = %letter,
            ms = t0.elapsed().as_millis() as u64,
            bytes = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0),
            "index uložen"
        ),
        Err(e) => tracing::warn!(volume = %letter, error = %e, "index se nepodařilo uložit"),
    }
}

/// Postaví index svazku znovu z MFT, mimo cestu uživatelova dotazu.
///
/// Pro jeden svazek běží nejvýš jedna obnova; bez toho by ji objednalo
/// každé hledání, dokud by ta první nedoběhla.
fn obnov_na_pozadi(
    fs_idx: &FsIndexes,
    cleanup: &CleanupShared,
    obnovovane: &Obnovovane,
    letter: char,
) {
    {
        let mut b = obnovovane.lock().expect("obnovovane lock");
        if !b.insert(letter) {
            return;
        }
    }
    NEOVERENE.lock().expect("neoverene lock").remove(&letter);
    let fs_idx = Arc::clone(fs_idx);
    let cleanup = Arc::clone(cleanup);
    let obnovovane = Arc::clone(obnovovane);
    let _ = std::thread::Builder::new()
        .name(format!("index-{letter}"))
        .spawn(move || {
            let _ = win_sys::threading::set_current_thread_below_normal();
            win_sys::threading::omez_vlakno(win_sys::threading::PODIL_CEKA_SE);
            let postaveny = {
                let _drzim = OBNOVA.lock().expect("obnova lock");
                fs_index::VolumeIndex::build(letter)
            };
            match postaveny {
                Ok(nova) => {
                    let entries = nova.len() as u64;
                    let nova = Arc::new(nova);
                    fs_idx
                        .lock()
                        .expect("fs index lock")
                        .insert(letter, (Arc::clone(&nova), Instant::now()));
                    if let Ok(mut c) = cleanup.lock() {
                        if let Some(e) = c.indexing.iter_mut().find(|e| e.0 == letter) {
                            *e = (letter, entries, true, None);
                        }
                    }
                    tracing::info!(volume = %letter, entries, "index obnoven na pozadí");
                    uloz_pokud_se_zmenil(&nova, letter);
                }
                Err(e) => {
                    // Svazek, který index ještě neměl: říct proč. Kdo ho
                    // má, hledá dál ve starém.
                    if let Ok(mut c) = cleanup.lock() {
                        if let Some(s) = c.indexing.iter_mut().find(|s| s.0 == letter && !s.2) {
                            *s = (letter, 0, true, Some(index_error_human(&e)));
                        }
                    }
                    tracing::warn!(volume = %letter, error = %e, "obnova indexu selhala")
                }
            }
            obnovovane.lock().expect("obnovovane lock").remove(&letter);
        });
}

/// Které svazky přibyly a které zmizely.
fn zmena_svazku(zname: &[char], ted: &[char]) -> (Vec<char>, Vec<char>) {
    let chybi = |z: &[char], v: &[char]| z.iter().filter(|l| !v.contains(l)).copied().collect();
    (chybi(ted, zname), chybi(zname, ted))
}

/// Doindexuje disk připojený (nebo odemčený) až za běhu a zmizelý pustí
/// z paměti. Rozbor disků se kvůli tomu neopakuje.
fn srovnej_svazky(fs_idx: &FsIndexes, cleanup: &CleanupShared, obnovovane: &Obnovovane) {
    let ted: Vec<char> = win_sys::volumes::volumes()
        .into_iter()
        .filter(|v| v.fixed && v.fs == "NTFS")
        .map(|v| v.letter)
        .collect();
    let nove = {
        let mut c = cleanup.lock().expect("cleanup lock");
        // Úvodní seznam ještě nevznikl.
        if c.indexing.is_empty() {
            return;
        }
        let zname: Vec<char> = c.indexing.iter().map(|s| s.0).collect();
        let (nove, zmizele) = zmena_svazku(&zname, &ted);
        c.indexing.retain(|s| !zmizele.contains(&s.0));
        c.indexing.extend(nove.iter().map(|&l| (l, 0, false, None)));
        drop(c);
        for l in zmizele {
            tracing::info!(volume = %l, "svazek zmizel, index uvolněn");
            fs_idx.lock().expect("fs index lock").remove(&l);
            NEOVERENE.lock().expect("neoverene lock").remove(&l);
        }
        nove
    };
    for l in nove {
        tracing::info!(volume = %l, "nový svazek, stavím index");
        obnov_na_pozadi(fs_idx, cleanup, obnovovane, l);
    }
}

/// Přihlášené účty (SID), jejichž registr je načtený.
fn prihlasene_ucty() -> std::collections::BTreeSet<String> {
    win_sys::consent::user_hives().into_iter().collect()
}

/// Účty s profilem na tomhle počítači, které teď přihlášené nejsou.
fn odhlasene_ucty() -> Vec<String> {
    let prihlasene = prihlasene_ucty();
    win_sys::registry::enum_subkeys(
        win_sys::registry::HKEY_LOCAL_MACHINE,
        r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList",
    )
    .into_iter()
    .filter(|s| s.starts_with("S-1-5-21") && !prihlasene.contains(s))
    .collect()
}

/// Najde až `limit` souborů, které klient smí vidět.
fn hledej(
    idx: &fs_index::VolumeIndex,
    dotaz: &str,
    limit: usize,
    profily: &mut crate::profily::Profily,
) -> Vec<fs_index::Hit> {
    // Druhé kolo jen když první zaplnily cizí profily.
    const NEJVIC: usize = 5000;
    let mut pocet = limit;
    loop {
        let nalezy = idx.search(dotaz, pocet);
        let vsechny = nalezy.len() < pocet;
        let mut smi: Vec<_> = nalezy.into_iter().filter(|h| profily.smi(&h.path)).collect();
        if smi.len() >= limit || vsechny || pocet >= NEJVIC {
            smi.truncate(limit);
            return smi;
        }
        pocet = NEJVIC;
    }
}

/// Handler, který jde doplnit za běhu: než se otevře databáze, odpovídá
/// jen nouzově.
type PlnyHandler = Arc<std::sync::OnceLock<ipc::server::Handler>>;

/// Spustí IPC server ve vlastním vlákně.
///
/// Služba obsazené jméno pipe zkouší pořád znovu — jinak by ji cizí
/// program, který si ho zabral, nechal po startu ležet. Konzolový režim
/// skončí hned: jméno drží nejspíš běžící služba.
fn spust_ipc(
    sluzba: bool,
    handler: ipc::server::Handler,
    stop: Arc<AtomicBool>,
) -> Result<std::thread::JoinHandle<()>, Error> {
    let mut bound = if sluzba { None } else { Some(ipc::server::bind()?) };
    Ok(std::thread::Builder::new()
        .name("ipc-server".into())
        .spawn(move || {
            // Záchranná síť: přechodné chyby si akceptační smyčka
            // řeší sama, ale kdyby přesto skončila chybou, server se
            // naváže znovu. Dřív se jen zalogovalo „IPC server spadl"
            // a služba dál sbírala data bez rozhraní až do ručního
            // restartu — SCM recovery nezabere, proces přece běží.
            let hlasky = ipc::server::Souhrn::new();
            while !stop.load(Ordering::SeqCst) {
                let b = match bound.take() {
                    Some(b) => b,
                    None => match ipc::server::bind() {
                        Ok(b) => b,
                        Err(e) => {
                            // Jméno drží jiný program, nebo ještě dobíhají
                            // spojení staré smyčky.
                            if let Some(pokusu) = hlasky.dalsi() {
                                tracing::warn!(
                                    error = %e,
                                    pid = ipc::server::drzitel(),
                                    pokusu,
                                    "IPC server se zatím nedá navázat"
                                );
                            }
                            wait_or_stop(&stop, Duration::from_secs(2));
                            continue;
                        }
                    },
                };
                match ipc::server::run(b, Arc::clone(&handler), Arc::clone(&stop)) {
                    Ok(()) => break,
                    Err(e) => {
                        tracing::error!(error = %e, "IPC server spadl, navazuji znovu");
                        wait_or_stop(&stop, Duration::from_secs(1));
                    }
                }
            }
        })?)
}

/// Pong; jiná verze se hlásí nejvýš jednou za minutu, ať smyčka z cizího
/// programu nevytlačí z logu všechno ostatní.
fn pong(verze: u32, started: Instant) -> Response {
    static JINA_VERZE: ipc::server::Souhrn = ipc::server::Souhrn::new();
    if verze != PROTOCOL_VERSION {
        if let Some(krat) = JINA_VERZE.dalsi() {
            tracing::warn!(
                client = verze,
                server = PROTOCOL_VERSION,
                krat,
                "klient s jinou verzí protokolu"
            );
        }
    }
    Response::Pong {
        protocol_version: PROTOCOL_VERSION,
        uptime_s: started.elapsed().as_secs(),
    }
}

/// Z mapy souborů programu vyřadí cesty v profilech, kam klient nesmí.
fn jen_viditelne(rows: &mut Vec<core_types::proc::AppPathRow>, klient: &ipc::server::ClientInfo) {
    let mut profily = crate::profily::Profily::new(|p| klient.smi_vypsat(p));
    rows.retain(|r| r.role == "registry" || profily.smi(&r.path));
}

/// Leží všechny mazané soubory mimo cizí profily? Bere i krátký tvar
/// (`C:\USERS~1\…`), pokud soubor existuje.
fn smi_na_soubory(action: &core_types::action::Action, klient: &ipc::server::ClientInfo) -> bool {
    let core_types::action::Action::DeleteFiles { paths } = action else {
        return true;
    };
    let mut profily = crate::profily::Profily::new(|p| klient.smi_vypsat(p));
    paths.iter().all(|p| {
        let p = p.trim();
        profily.smi(p)
            && (!win_sys::fspath::je_mistni_cesta(p)
                || win_sys::fspath::full_long_path(p).is_none_or(|c| profily.smi(&c)))
    })
}

/// Složka, ve které databáze leží nebo naposledy ležela.
fn slozka_db(db: &std::path::Path) -> &std::path::Path {
    db.parent().unwrap_or(db)
}

/// Kde databáze je a kam se má přesunout (Nastavení).
fn umisteni_db(db: &std::path::Path, cfg: &RwLock<Config>, chyba: &RwLock<String>) -> Response {
    let wanted = cfg.read().expect("config lock poisoned").db_dir.trim().to_string();
    let vychozi = store::data_dir().unwrap_or_default();
    let ted = slozka_db(db);
    // Přání, které nejde splnit, čeká dál; proč, říká `move_error`.
    let pending = crate::uloziste::cilova_slozka(
        &wanted,
        ted,
        &vychozi,
        &crate::config::is_fixed_drive,
    )
    .map_or(true, |c| !crate::uloziste::stejna(&c, ted));
    Response::DbLocation {
        bytes: db_size_bytes(db),
        free_bytes: win_sys::volumes::free_bytes(ted).unwrap_or(0),
        pending,
        move_error: chyba.read().expect("db error lock").clone(),
        current_path: db.display().to_string(),
        wanted_dir: wanted,
        default_dir: vychozi.display().to_string(),
    }
}

/// Uloží přání, kam s databází. Jen pro elevovaného správce: služba tu
/// jako SYSTEM zakládá složku a zapisuje do cesty, kterou určil klient,
/// a pipe smí otevřít každý přihlášený.
fn uloz_umisteni(
    cfg_path: &std::path::Path,
    dir: &str,
    db: &std::path::Path,
    cfg: &RwLock<Config>,
    klient: &ipc::server::ClientInfo,
) -> Response {
    if !klient.is_elevated_admin() {
        return Response::Error {
            message: "Přesun databáze smí jen správce — spusť Winsent jako správce \
                      (pravým tlačítkem → Spustit jako správce)."
                .into(),
        };
    }
    match crate::config::set_db_dir(cfg_path, dir, slozka_db(db)) {
        Ok(ulozeno) => {
            // Propsat i do sdílené konfigurace hned: hot-reload změnu
            // zachytí až za chvíli, ale UI se ptá okamžitě po uložení.
            cfg.write().expect("config lock poisoned").db_dir = ulozeno;
            Response::Ok
        }
        Err(e) => Response::Error {
            message: e.to_string(),
        },
    }
}

/// Spustí démona a blokuje, dokud `stop` nenastaví okolí (SCM handler
/// nebo Ctrl+C). Vrací se až po korektním úklidu. `sluzba` = běží pod
/// SCM, ne v konzoli.
pub fn run(stop: Arc<AtomicBool>, sluzba: bool) -> Result<(), Error> {
    let started = Instant::now();
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        "syswatch démon startuje"
    );

    // Kontrola integrity vlastních binárek (SPEC kap. 2.3). Během
    // vývoje nepodepsané → jen varování; fatální bude s code signingem (v11).
    crate::integrity::report_own_binaries();

    // Úklid archivů černé skříňky hned při startu — ne až při dalším
    // pádu. Nahromaděné 64MB soubory z minula musí zmizet teď.
    if let Ok(dir) = store::data_dir() {
        prune_incident_etls(&dir);
    }

    // Konfigurace: načíst (případně založit default soubor) + hot-reload.
    let cfg_path = store::data_dir()?.join("config.toml");
    let cfg: Arc<RwLock<Config>> = Arc::new(RwLock::new(crate::config::load_or_create(&cfg_path)?));
    // Watcher musí zůstat živý po celou dobu běhu — drop by reload vypnul.
    let _cfg_watcher = crate::config::watch(&cfg_path, Arc::clone(&cfg))?;

    // SQLite store: otevření + migrace. Zápis vzorků i retence běží
    // v jediném zapisovacím vlákně (SQLite má jednoho zapisovatele)
    // na BELOW_NORMAL prioritě (SPEC kap. 3.4, 8).
    // Umístění databáze si smí uživatel přesunout (config `db_dir`).
    // Stěhuje se JEDINĚ tady, dokud ji nikdo nedrží otevřenou; kdyby se
    // přesun nepovedl, zůstane se u starého místa a jen se to zaloguje —
    // data jsou přednější než přání.
    // Proč se přesun nepovedl — pro UI. Samotný log nestačí: uživatel
    // si o přesun řekl, ten se tiše neprovedl a v Nastavení by dál
    // svítilo „čeká na restart" donekonečna (SPEC 22: nic neselhává mlčky).
    let db_move_error: Arc<RwLock<String>> = Arc::new(RwLock::new(String::new()));
    // Handler IPC se doplní, až bude z čeho odpovídat. Server se spouští
    // dřív jen tehdy, když se na databázi čeká: okno pak ukáže proč
    // a jde zvolit jiné místo.
    let plny: PlnyHandler = Arc::default();
    let mut ipc_handle = None;
    let opustit = Arc::new(AtomicBool::new(false));
    let vychozi = store::data_dir()?;
    let mut pauza = Duration::from_secs(5);
    let mut posledni = String::new();
    let (conn, db_path) = loop {
        let prani = cfg.read().expect("config lock poisoned").db_dir.clone();
        // ODKUD se stěhuje, říká stopa, ne config. Config nese jen
        // přání „kam"; kdyby se vycházelo z výchozího místa, návrat
        // z jiného disku by nic nepřesunul a založila by se prázdná
        // databáze vedle té plné.
        let ted = store::db_current_dir()?;
        let vysledek = crate::uloziste::otevri(&crate::uloziste::Zadani {
            vychozi: &vychozi,
            ted: &ted,
            prani: &prani,
            opustit: opustit.load(Ordering::SeqCst),
            pevny: &crate::config::is_fixed_drive,
            dostupny: &crate::uloziste::svazek_dostupny,
            zamykat: true,
        });
        let proc_ne = match vysledek {
            Ok(o) => {
                store::set_db_current_dir(slozka_db(&o.cesta));
                if !o.duvod.is_empty() {
                    tracing::warn!("{}", o.duvod);
                }
                *db_move_error.write().expect("db error lock") = o.duvod;
                break (o.conn, o.cesta);
            }
            Err(e) => e,
        };
        // Do logu jen změna důvodu, ne každý pokus.
        if proc_ne != posledni {
            tracing::error!("databáze zatím nejde otevřít: {proc_ne}");
        }
        *db_move_error.write().expect("db error lock") = proc_ne.clone();
        posledni = proc_ne;
        if ipc_handle.is_none() {
            let (cfg, cfg_path, chyba, opustit, plny) = (
                Arc::clone(&cfg),
                cfg_path.clone(),
                Arc::clone(&db_move_error),
                Arc::clone(&opustit),
                Arc::clone(&plny),
            );
            let db = ted.join(store::DB_FILE);
            let handler: ipc::server::Handler = Arc::new(move |req, klient: &_| {
                if let Some(h) = plny.get() {
                    return h(req, klient);
                }
                match req {
                    Request::Ping { protocol_version } => pong(protocol_version, started),
                    Request::QueryDbLocation => umisteni_db(&db, &cfg, &chyba),
                    Request::SetDbDir { dir } => {
                        let r = uloz_umisteni(&cfg_path, &dir, &db, &cfg, klient);
                        if matches!(r, Response::Ok) {
                            opustit.store(true, Ordering::SeqCst);
                        }
                        r
                    }
                    _ => Response::Error {
                        message: chyba.read().expect("db error lock").clone(),
                    },
                }
            });
            ipc_handle = Some(spust_ipc(sluzba, handler, Arc::clone(&stop))?);
        }
        let do_kdy = Instant::now() + pauza;
        let predtim = opustit.load(Ordering::SeqCst);
        while Instant::now() < do_kdy && opustit.load(Ordering::SeqCst) == predtim {
            wait_or_stop(&stop, Duration::from_secs(1));
            if stop.load(Ordering::SeqCst) {
                if let Some(h) = ipc_handle.take() {
                    ipc::server::wake();
                    let _ = h.join();
                }
                return Ok(());
            }
        }
        pauza = (pauza * 2).min(Duration::from_secs(60));
    };
    tracing::info!(db = %db_path.display(), "databáze otevřena, schéma zmigrováno");

    // Sampler se inicializuje před store vláknem — statické info
    // komponent (SPEC 15.1) vzniká jednou a názvy disků se zapíšou
    // hlavním spojením, dokud ho máme.
    let sampler_state = collector_proc::init(&cfg.read().expect("config lock poisoned"))?;
    let statics = collector_proc::static_info(&sampler_state);
    let mut zname_disky = statics.disks.clone();
    // Sdílená cache ikon aplikací — plní identity worker, čte IPC handler.
    let icon_store = collector_proc::icon_store(&sampler_state);
    // Klon pro inventární vlákno (ikony i pro neběžící aplikace).
    let icon_store_inv = Arc::clone(&icon_store);
    if let Err(e) = store::samples::upsert_disk_names(&conn, &statics.disks) {
        tracing::warn!(error = %e, "zápis názvů disků selhal");
    }
    // Seznam disků se za běhu mění, zbytek ne.
    let statics = Arc::new(RwLock::new(statics));

    // Nečisté vypnutí + BSOD sken (SPEC 16.2) — ještě hlavním spojením,
    // před startem zapisovacího vlákna.
    startup_crash_scan(&conn);

    // ETW (v3, SPEC 3.2): realtime události procesů + černá skříňka.
    // Selhání degraduje (bez pádů procesů), službu neshazuje.
    let mut etw = match collector_etw::init(&cfg.read().expect("config lock poisoned")) {
        Ok(s) => Some(s),
        Err(e) => {
            tracing::warn!(error = %e, "ETW nedostupné — pády procesů se nezaznamenají");
            None
        }
    };
    let etl_path = etw.as_ref().and_then(|s| s.etl_path.clone());

    // Heartbeat detekce záseku (SPEC 3.3) — TIME_CRITICAL vlákno.
    let mut stall = match collector_proc::stall::Detector::start() {
        Ok(d) => Some(d),
        Err(e) => {
            tracing::warn!(error = %e, "detektor záseků se nespustil");
            None
        }
    };

    // Kanál sampler → zapisovací vlákno. Bounded: když zápis nestíhá
    // (disk saturovaný), vzorky se zahazují — sampler NIKDY nesmí
    // blokovat na I/O (SPEC kap. 3.4). Události jdou týmž kanálem —
    // DB má jediného zapisovatele.
    let (sample_tx, sample_rx) = std::sync::mpsc::sync_channel::<crate::incidents::StoreMsg>(16);
    // Klony pro inventární vlákno a IPC handler (lazy velikosti cest).
    let inv_tx = sample_tx.clone();
    let size_tx = sample_tx.clone();
    // Klon pro sledování oprávnění (v9D) — vlákno spí na registru.
    let perm_tx = sample_tx.clone();
    // Klon pro doplnění přehledu za den před aktualizací.
    let prehled_tx = sample_tx.clone();
    let teploty_tx = sample_tx.clone();
    // Klon pro audit akcí: jen budí zapisovací vlákno (UvolniZamek).
    let audit_tx = sample_tx.clone();

    // Žádost auditu akcí o uvolnění zámku DB (viz Davka::zadost).
    let uvolni_zapis = Arc::new(AtomicBool::new(false));
    let store_handle = {
        let stop = Arc::clone(&stop);
        let cfg = Arc::clone(&cfg);
        let uvolni = Arc::clone(&uvolni_zapis);
        std::thread::Builder::new()
            .name("store-writer".into())
            .spawn(move || store_loop(conn, cfg, stop, sample_rx, uvolni))?
    };

    // Sampler procesů (v1, SPEC kap. 3.1): 1 Hz vlákno plní sdílený
    // poslední vzorek (pro IPC) a posílá tick zapisovacímu vláknu.
    let live: Arc<RwLock<LiveSample>> = Arc::new(RwLock::new(LiveSample::default()));
    // Trafik per PID za poslední sekundu (v9, ETW Kernel-Network):
    // sampler mapu 1×/s vymění, IPC handler z ní čte. Vždy jen
    // poslední sekunda — nemá jak růst.
    let net_rates: Arc<std::sync::Mutex<win_sys::etw::NetTotalsByPid>> =
        Arc::new(std::sync::Mutex::new(Default::default()));
    // Přehled po 10 s; poslední minutu z něj čte IPC rovnou z paměti.
    let sber = Arc::new(std::sync::Mutex::new(crate::prehled::Sber::default()));
    let sber_ipc = Arc::clone(&sber);
    let sampler_handle = {
        let stop = Arc::clone(&stop);
        let live = Arc::clone(&live);
        let net_rates = Arc::clone(&net_rates);
        let mut state = sampler_state;
        let statics = Arc::clone(&statics);
        std::thread::Builder::new()
            .name("sampler".into())
            .spawn(move || {
                use crate::incidents::{classify_stall, crash_detail, is_crash_exit, json_str, StoreMsg};
                // Jména/identity naposledy viděných PIDů — proces, který
                // umřel, už v aktuálním vzorku není a jeho stop event
                // navíc dorazí z ETW bufferů až o pár sekund později.
                // Záznamy se proto drží 15 s po posledním spatření.
                let mut seen: std::collections::HashMap<u32, (String, String, String, i64)> =
                    std::collections::HashMap::new();
                let mut last_stall_ts: i64 = 0;
                let mut last_sent_ts: i64 = 0;
                // Rate-limit incidentů: jedna aplikace max 1 incident
                // pádu za 2 minuty (opakované pády = tentýž problém).
                let mut last_crash: std::collections::HashMap<String, i64> =
                    std::collections::HashMap::new();
                // Kdy se naposledy odebrala síťová statistika z ETW —
                // pod zátěží není interval smyčky přesně sekunda.
                let mut last_net_take = Instant::now();

                while !stop.load(Ordering::SeqCst) {
                    match collector_proc::tick(&mut state) {
                        Ok((procs, system)) => {
                            let ts = unix_now();
                            let disky = collector_proc::disky(&state);
                            if disky != zname_disky.as_slice() {
                                // Připojený nebo odpojený disk: jméno pro
                                // přehled i pro grafy z historie. Plný kanál
                                // = zkusí se to příští sekundu znovu.
                                let nove = disky.to_vec();
                                statics.write().expect("statics lock").disks = nove.clone();
                                if sample_tx.try_send(StoreMsg::JmenaDisku(nove.clone())).is_ok() {
                                    zname_disky = nove;
                                }
                            }
                            if let Some(k) = sber.lock().expect("sber lock").posun(ts) {
                                if sample_tx.try_send(StoreMsg::Prehled(vec![k])).is_err() {
                                    tracing::warn!("přehled zahozen — zápis nestíhá");
                                }
                            }
                            // Trafik per PID od minulého ticku (v9).
                            //
                            // Nasčítané bajty je nutné vydělit skutečně
                            // uplynulým časem, ne konstantní sekundou:
                            // při záseku se smyčka opozdí a rychlosti by
                            // nesouhlasily přesně v okamžiku, kdy se
                            // uživatel dívá, co systém brzdí.
                            if let Some(etw_state) = etw.as_ref() {
                                let now = Instant::now();
                                let secs = now.duration_since(last_net_take).as_secs_f64();
                                last_net_take = now;
                                let raw = collector_etw::take_net(etw_state);
                                let scale = if secs > 0.05 { 1.0 / secs } else { 1.0 };
                                if !raw.is_empty() {
                                    let podle_pid: std::collections::HashMap<u32, &ProcRow> =
                                        procs.iter().map(|p| (p.pid, p)).collect();
                                    sber.lock().expect("sber lock").pricti_sit(&raw, |pid| {
                                        let (identity_key, app_name, publisher) =
                                            match podle_pid.get(&pid) {
                                                Some(p) => (
                                                    p.identity_key.clone(),
                                                    p.app_name.clone(),
                                                    p.publisher.clone(),
                                                ),
                                                // Právě skončil — sampler ho ještě pamatuje.
                                                None => {
                                                    let s = seen.get(&pid)?;
                                                    (s.2.clone(), s.1.clone(), None)
                                                }
                                            };
                                        (!identity_key.is_empty()).then_some(
                                            crate::prehled::Majitel {
                                                identity_key,
                                                app_name,
                                                publisher,
                                            },
                                        )
                                    });
                                }
                                let mut po_pid = win_sys::etw::NetTotalsByPid::new();
                                for (k, (rx, tx)) in raw {
                                    let e = po_pid.entry(k.pid).or_default();
                                    e.0 += rx;
                                    e.1 += tx;
                                }
                                *net_rates.lock().expect("net rates lock") = po_pid
                                    .into_iter()
                                    .map(|(pid, (rx, tx))| {
                                        (
                                            pid,
                                            (
                                                (rx as f64 * scale) as u64,
                                                (tx as f64 * scale) as u64,
                                            ),
                                        )
                                    })
                                    .collect();
                            }
                            // Pády procesů z ETW exit kódů (SPEC 16.1).
                            if let Some(etw_state) = etw.as_mut() {
                                for ev in collector_etw::drain(etw_state) {
                                    if let collector_etw::ProcEvent::Stop { ts, pid, exit_code } =
                                        ev
                                    {
                                        if is_crash_exit(exit_code) {
                                            let (name, app, key, _) =
                                                seen.get(&pid).cloned().unwrap_or_default();
                                            let detail =
                                                crash_detail(exit_code, &name, &app);
                                            let _ = sample_tx.try_send(StoreMsg::Event {
                                                ts,
                                                kind: "proc_crash",
                                                pid: Some(pid),
                                                detail: detail.clone(),
                                            });
                                            // Incident jen pro proces, který sampler
                                            // znal jménem (žil ≥ 1 tick) — filtruje
                                            // sub-sekundové workery; a max 1×/2 min
                                            // na aplikaci.
                                            let rate_key =
                                                if key.is_empty() { name.clone() } else { key.clone() };
                                            let recently = last_crash
                                                .get(&rate_key)
                                                .is_some_and(|&t| ts - t < 120);
                                            if !name.is_empty() && !recently {
                                                last_crash.insert(rate_key, ts);
                                                // U systémové skupiny („Windows")
                                                // je viníkem konkrétní proces —
                                                // „pád aplikace Windows" nic neříká.
                                                let is_os = key.starts_with("os:");
                                                let _ = sample_tx.try_send(StoreMsg::Incident {
                                                    ts,
                                                    kind: "app_crash",
                                                    identity_key: (!key.is_empty())
                                                        .then_some(key),
                                                    culprit: Some(if app.is_empty() || is_os {
                                                        name
                                                    } else {
                                                        app
                                                    }),
                                                    detail,
                                                    etl_path: etl_path.clone(),
                                                    window_from: ts - 300,
                                                    window_to: ts + 30,
                                                });
                                            }
                                        }
                                    }
                                }
                            }
                            // Záseky: heartbeat hity → klasifikace z metrik
                            // aktuálního vzorku (SPEC 3.3).
                            if let Some(det) = stall.as_mut() {
                                for hit in det.drain() {
                                    if hit.ts - last_stall_ts < 10 {
                                        continue; // pokračování téhož záseku
                                    }
                                    // Hit, který ležel v kanálu přes uspání.
                                    // Těsně před spánkem systém vlákna
                                    // přibrzdí (naměřeno 475 ms), heartbeat
                                    // to ohlásí, a sampler si hit vybere
                                    // až po probuzení — o hodiny později.
                                    // Klasifikace podle metrik PO probuzení
                                    // by mu přišila nesmyslnou příčinu
                                    // i viníka. Sampler kanál vybírá nejvýš
                                    // po sekundě, takže skutečný hit nikdy
                                    // není starší než pár sekund.
                                    if ts - hit.ts > 60 {
                                        tracing::info!(
                                            lag_ms = hit.lag_ms,
                                            stari_s = ts - hit.ts,
                                            "zásek před uspáním — nezapisuje se"
                                        );
                                        continue;
                                    }
                                    last_stall_ts = hit.ts;
                                    let v = classify_stall(&system, &procs);
                                    let top: Vec<String> = v
                                        .top
                                        .iter()
                                        .map(|(pid, name, val)| {
                                            format!(
                                                "{{\"pid\":{pid},\"name\":\"{}\",\"value\":{val:.0}}}",
                                                json_str(name)
                                            )
                                        })
                                        .collect();
                                    let detail = format!(
                                        "{{\"lag_ms\":{},\"cause\":\"{}\",\"top\":[{}]}}",
                                        hit.lag_ms,
                                        v.cause,
                                        top.join(",")
                                    );
                                    tracing::warn!(
                                        lag_ms = hit.lag_ms,
                                        cause = v.cause,
                                        "detekován zásek systému"
                                    );
                                    let _ = sample_tx.try_send(StoreMsg::Event {
                                        ts: hit.ts,
                                        kind: "stall",
                                        pid: v.culprit.as_ref().map(|c| c.0),
                                        detail: detail.clone(),
                                    });
                                    let _ = sample_tx.try_send(StoreMsg::Incident {
                                        ts: hit.ts,
                                        kind: "stall",
                                        identity_key: v
                                            .culprit
                                            .as_ref()
                                            .map(|c| c.2.clone())
                                            .filter(|k| !k.is_empty()),
                                        culprit: v.culprit.as_ref().map(|c| c.1.clone()),
                                        detail,
                                        etl_path: etl_path.clone(),
                                        // Strop pojistkou: kdyby se do lagu
                                        // přece jen dostal spánek, okno se
                                        // nesmí roztáhnout přes celou noc.
                                        window_from: hit.ts - 10 - (hit.lag_ms / 1000).min(300) as i64,
                                        window_to: hit.ts + 10,
                                    });
                                }
                            }
                            // Aktualizace mapy viděných PIDů až PO obsluze
                            // stop událostí (umřelé procesy potřebují stará
                            // jména); staré záznamy vypadnou po 15 s.
                            for p in &procs {
                                seen.insert(
                                    p.pid,
                                    (
                                        p.name.clone(),
                                        p.app_name.clone(),
                                        p.identity_key.clone(),
                                        ts,
                                    ),
                                );
                            }
                            seen.retain(|_, (_, _, _, last)| ts - *last < 15);
                            // Do DB max 1 vzorek/s.
                            if ts != last_sent_ts {
                                last_sent_ts = ts;
                                sber.lock()
                                    .expect("sber lock")
                                    .pricti_zatez(&procs, system.mem_total_mb);
                                // Plný kanál = zápis nestíhá; vzorek se
                                // zahodí a zaloguje, sampler neblokuje.
                                if let Err(std::sync::mpsc::TrySendError::Full(_)) = sample_tx
                                    .try_send(StoreMsg::Tick(ts, procs.clone(), system.clone()))
                                {
                                    tracing::warn!("zapisovací vlákno nestíhá — vzorek zahozen");
                                }
                            }
                            let mut slot = live.write().expect("live lock poisoned");
                            slot.last_ts = ts;
                            slot.degraded = collector_proc::degraded(&state);
                            slot.procs = procs;
                            slot.system = system;
                        }
                        // Kolektor nesmí shodit službu — chyba se loguje
                        // a další tick to zkusí znovu (SPEC kap. 22).
                        Err(e) => tracing::error!(error = %e, "tick sampleru selhal"),
                    }
                    // Pořád jednou za sekundu, i po záseku. Dřív se na
                    // 10 s přešlo na 10 Hz, jenže okno i databáze berou
                    // vzorek po sekundě, takže to nikdo neviděl, a slabý
                    // počítač to dotlačilo k dalšímu záseku a dalším 10 s.
                    wait_or_stop(&stop, Duration::from_millis(1000));
                }
                if let Some(s) = etw.take() {
                    collector_etw::shutdown(s);
                }
                drop(stall.take());
                collector_proc::shutdown(state);
                // Drop sample_tx → zapisovací vlákno pozná konec.
            })?
    };

    // MFT indexy svazků (v4C, SPEC 11.2): staví se on-demand, drží se
    // v paměti a po 5 min nečinnosti je janitor uvolní (paměťový
    // rozpočet — velký svazek je ~50 MB indexu).
    //
    // Hodnotou je Arc, ne index sám: díky tomu se dá vložit do mapy
    // hned po stavbě a zároveň si ho nechat pro úklidovou analýzu, aniž
    // by se přes ni musel držet zámek mapy (ta analýza běží desítky
    // sekund a hledání by po tu dobu čekalo).
    let fs_indexes: FsIndexes = Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));
    let fs_indexes_janitor = Arc::clone(&fs_indexes);
    // Pojistka proti souběžným stavbám. Hledání umí index dostavět
    // (janitor ho po nečinnosti uvolní), jenže UI se ptá na všechny
    // svazky naráz a při psaní i několikrát za sebou — bez tohohle
    // zámku by pár úhozů do klávesnice znamenalo několik souběžných
    // čtení celé $MFT.
    let fs_build_lock: Arc<std::sync::Mutex<()>> = Arc::new(std::sync::Mutex::new(()));
    let fs_obnovovane: Obnovovane = Arc::new(std::sync::Mutex::new(std::collections::HashSet::new()));

    // Úklidová analýza (v4E): auto-indexace všech NTFS svazků na pozadí
    // + duplicity/0B/junk. Stav sdílený s IPC (progres do UI).
    doplnit_prehled(&db_path, Arc::clone(&stop), Arc::clone(&live), prehled_tx);
    merit_disky(Arc::clone(&stop), teploty_tx);
    let cleanup: CleanupShared = Arc::new(std::sync::Mutex::new(CleanupState::default()));
    let cleanup_ipc = Arc::clone(&cleanup);
    let fs_indexes_auto = Arc::clone(&fs_indexes);
    let cleanup_handle = {
        let stop = Arc::clone(&stop);
        std::thread::Builder::new()
            .name("cleanup".into())
            .spawn(move || {
                let _ = win_sys::threading::set_current_thread_below_normal();
                let letters: Vec<char> = win_sys::volumes::volumes()
                    .into_iter()
                    .filter(|v| v.fixed && v.fs == "NTFS")
                    .map(|v| v.letter)
                    .collect();
                {
                    let mut c = cleanup.lock().expect("cleanup lock");
                    c.indexing = letters.iter().map(|&l| (l, 0, false, None)).collect();
                }

                // Uložené indexy z minulého běhu, HNED — ještě před
                // uklidněním systému. Hledání má fungovat od první
                // vteřiny, ne až za půl minuty; čtení souboru je proti
                // stavbě z MFT zlomek času.
                // Po pádu uprostřed zápisu zůstávají rozpracované
                // soubory a nikdo jiný je neuklidí.
                fs_index::snapshot::uklid_rozpracovane();

                let mut nactene: std::collections::HashSet<char> = std::collections::HashSet::new();
                for &letter in &letters {
                    if stop.load(Ordering::SeqCst) {
                        return;
                    }
                    let t0 = Instant::now();
                    let Some((idx, _ulozeno)) = fs_index::snapshot::nacti(letter) else {
                        continue;
                    };
                    let entries = idx.len() as u64;
                    fs_indexes_auto
                        .lock()
                        .expect("fs index lock")
                        .insert(letter, (Arc::new(idx), Instant::now()));
                    if let Ok(mut c) = cleanup.lock() {
                        if let Some(e) = c.indexing.iter_mut().find(|e| e.0 == letter) {
                            *e = (letter, entries, true, None);
                        }
                    }
                    nactene.insert(letter);
                    if fs_index::snapshot::stari_s(letter)
                        .is_none_or(|s| s > fs_index::snapshot::CERSTVOST_S)
                    {
                        NEOVERENE.lock().expect("neoverene lock").insert(letter);
                    }
                    tracing::info!(
                        volume = %letter,
                        entries,
                        ms = t0.elapsed().as_millis() as u64,
                        "uložený index načten"
                    );
                }

                // Výsledek z minula ukázat hned. Dokud platí, není co
                // dělat: hledat je z čeho a index se obnoví, až ho někdo
                // otevře (NEOVERENE).
                let mut plati = false;
                if let Some(mut r) = nacti_rozbor() {
                    plati = rozbor_plati(r.finished_ts, unix_now());
                    if plati {
                        // Dočasné soubory se uklízejí nejčastěji, stará
                        // velikost by po restartu mátla.
                        win_sys::threading::omez_vlakno(win_sys::threading::PODIL_TISE);
                        r.junk = r
                            .junk
                            .into_iter()
                            .map(|(p, _)| {
                                let v = fs_index::dir_size_bounded(&p, 100_000);
                                (p, v)
                            })
                            .filter(|(_, v)| *v > 0)
                            .collect();
                    }
                    cleanup.lock().expect("cleanup lock").report = Some(r);
                } else if let Ok(mut c) = cleanup.lock() {
                    // Ať okno řekne „počítám", ne prázdno.
                    c.running = true;
                }
                if plati && nactene.len() == letters.len() {
                    tracing::info!("rozbor disků je čerstvý, po startu se nepočítá");
                    return;
                }

                // Odklad před čtením MFT všech svazků. Když je z čeho
                // hledat, počká se, až se systém po startu usadí;
                // když ne, čeká na index uživatel a protahovat mu to
                // nemá důvod. Úplně bez odkladu to ale taky nejde —
                // vlákno má sice nižší prioritu procesoru, ale ne I/O,
                // takže by se pralo se startem Windows.
                wait_or_stop(
                    &stop,
                    Duration::from_secs(if nactene.is_empty() { 3 } else { 120 }),
                );
                win_sys::threading::omez_vlakno(if nactene.is_empty() {
                    win_sys::threading::PODIL_CEKA_SE
                } else {
                    win_sys::threading::PODIL_TISE
                });
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                let mut built = Vec::new();
                for &letter in &letters {
                    if stop.load(Ordering::SeqCst) {
                        return;
                    }
                    // Starou kopii pustit PŘED stavbou nové: jinak
                    // by obě existovaly současně a u systémového svazku
                    // je to čtvrt gigabajtu navíc (naměřeno ~227 MB na
                    // kopii). Hledání, které mezitím přijde, si index
                    // obstará samo.
                    let stara = fs_indexes_auto
                        .lock()
                        .expect("fs index lock")
                        .remove(&letter)
                        .is_some();
                    let progress = Arc::clone(&cleanup);
                    match fs_index::VolumeIndex::build_with(letter, move |n| {
                        let mut c = progress.lock().expect("cleanup lock");
                        if let Some(e) = c.indexing.iter_mut().find(|e| e.0 == letter) {
                            e.1 = n;
                        }
                    }) {
                        Ok(idx) => {
                            let entries = idx.len() as u64;
                            let idx = Arc::new(idx);
                            // Do sdílené mapy JEŠTĚ PŘED ohlášením
                            // „hotovo". Opačné pořadí dělalo okno, kdy
                            // UI svazek nabízelo a služba na něj
                            // odpovídala „index svazku není postavený":
                            // index se totiž vkládal až za úklidovou
                            // analýzou a za největšími položkami všech
                            // svazků — naměřeno sedm minut, po které
                            // hledání na tom disku tiše nenacházelo nic.
                            fs_indexes_auto
                                .lock()
                                .expect("fs index lock")
                                .insert(letter, (Arc::clone(&idx), Instant::now()));
                            let mut c = cleanup.lock().expect("cleanup lock");
                            if let Some(e) = c.indexing.iter_mut().find(|e| e.0 == letter) {
                                *e = (letter, entries, true, None);
                            }
                            NEOVERENE.lock().expect("neoverene lock").remove(&letter);
                            tracing::info!(volume = %letter, entries, "auto-index hotový");
                            // Zámek stavu se pouští PŘED uložením:
                            // zápis stovek megabajtů drží kolem 300 ms
                            // a po tu dobu by na něj čekalo hledání.
                            drop(c);
                            // Uložit na disk: příští start i příští
                            // uvolnění janitorem pak nestojí novou
                            // stavbu z MFT.
                            uloz_pokud_se_zmenil(&idx, letter);
                            built.push(idx);
                        }
                        Err(e) => {
                            // Chybu si pamatujeme a řekneme ji v UI —
                            // „disk chybí" je horší než „nešel a proč".
                            //
                            // Ale JEN když opravdu není z čeho hledat.
                            // Když se před chvílí načetl uložený index,
                            // svazek prohledat jde; označit ho za vadný
                            // by ho vyhodilo z nabídky až do restartu
                            // služby, protože chybu odsud nikdo nemaže.
                            if !stara {
                                let mut c = cleanup.lock().expect("cleanup lock");
                                if let Some(slot) = c.indexing.iter_mut().find(|s| s.0 == letter) {
                                    *slot = (letter, 0, true, Some(index_error_human(&e)));
                                }
                            } else if let Some(idx) = fs_indexes_auto
                                .lock()
                                .expect("fs index lock")
                                .get(&letter)
                                .map(|(i, _)| Arc::clone(i))
                            {
                                // Index si mezitím obstaralo hledání —
                                // ať se neztratí ze seznamu k analýze.
                                built.push(idx);
                            }
                            tracing::warn!(volume = %letter, error = %e, "auto-index selhal")
                        }
                    }
                }
                // Index je, na zbytek už nikdo nečeká.
                win_sys::threading::omez_vlakno(win_sys::threading::PODIL_TISE);
                // Analýza nad indexy, které už jsou i ve sdílené mapě
                // (zámek se nedrží — hledání jede dál).
                cleanup.lock().expect("cleanup lock").running = true;
                let t0 = Instant::now();
                let refs: Vec<&fs_index::VolumeIndex> = built.iter().map(|i| i.as_ref()).collect();
                let rep = fs_index::cleanup_analysis(&refs);
                tracing::info!(
                    dups = rep.dups.len(),
                    zero = rep.zero_byte.len(),
                    ms = t0.elapsed().as_millis() as u64,
                    "úklidová analýza hotová"
                );
                // Největší soubory a složky po svazcích (v4F) — jeden
                // průchod stromem, velikosti z directory enumerace.
                let mut big_files = Vec::new();
                let mut big_dirs = Vec::new();
                for &letter in &letters {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    let t = Instant::now();
                    // Rozbor umí běžet minuty (naměřeno 290 s). Musí se
                    // umět přerušit, jinak drží celou službu při životě
                    // a instalátor marně čeká, až se zastaví.
                    let cancel = Arc::clone(&stop);
                    let b = fs_index::largest_items_until(&format!("{letter}:\\"), 60, 900_000, &|| {
                        cancel.load(Ordering::SeqCst)
                    });
                    tracing::info!(
                        volume = %letter,
                        ms = t.elapsed().as_millis() as u64,
                        "největší položky spočteny"
                    );
                    big_files.extend(b.files.into_iter().map(|(p, s)| (letter, p, s)));
                    big_dirs.extend(b.dirs.into_iter().map(|(p, s)| (letter, p, s)));
                }
                // Přerušený výpočet je neúplný, ten se den držet nesmí.
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                let report = core_types::proc::CleanupReport {
                    dups: rep.dups,
                    zero_byte: rep.zero_byte,
                    junk: rep.junk,
                    finished_ts: unix_now(),
                    big_files,
                    big_dirs,
                };
                uloz_rozbor(&report);
                let mut c = cleanup.lock().expect("cleanup lock");
                c.running = false;
                c.report = Some(report);
            })?
    };


    // Oprávnění (v9D): sledovat, ne se ptát.
    //
    // ConsentStore si pamatuje jen POSLEDNÍ použití — jakmile aplikace
    // sáhne na mikrofon podruhé, ten předchozí záznam přepíše. Kdyby se
    // sekce jen dotazovala při otevření, historie by z principu nemohla
    // vzniknout a krátká použití mezi dvěma pohledy by se ztratila úplně.
    // Vlákno proto spí na `RegNotifyChangeKeyValue` a probouzí se, jen
    // když se v registru něco hne (SPEC 13.4 to přímo předepisuje).
    let permwatch_handle = {
        let stop = Arc::clone(&stop);
        // Vlákno potřebuje živý snímek procesů — bez něj by nešlo
        // ověřit, že aplikace s otevřenou relací vůbec běží.
        let live = Arc::clone(&live);
        let tx = perm_tx;
        std::thread::Builder::new()
            .name("permwatch".into())
            .spawn(move || {
                let _ = win_sys::threading::set_current_thread_below_normal();
                const STORE_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";
                // Sleduje se hive prvního skutečného uživatele. Číst se
                // pak čtou hive všechny — na stroji s víc účty se změny
                // těch ostatních zachytí při nejbližší události, nejpozději
                // při pravidelném potvrzení (viz REFRESH níž).
                //
                // Hive se vybírá znovu, kdykoli sledovaný chybí: služba
                // startuje souběžně s přihlášením a hive uživatele často
                // ještě není načtený, po odhlášení zase zmizí. Dřív se
                // vybral jen jednou při startu — po bootu pak sledování
                // změn nikdy nenaběhlo (krátká použití mezi minutovými
                // čteními se ztrácela) a po odhlášení se vlákno točilo
                // na 100 % jádra nad klíčem, který nejde otevřít.
                // Přednost má hive, ve kterém ConsentStore opravdu je
                // (hive naplánované úlohy jiného účtu ho mít nemusí).
                let dostupny = |k: &str| {
                    !win_sys::registry::enum_subkeys(win_sys::registry::HKEY_USERS, k).is_empty()
                };
                let vyber = || {
                    let klice: Vec<String> = win_sys::consent::user_hives()
                        .into_iter()
                        .map(|sid| format!(r"{sid}\{STORE_KEY}"))
                        .collect();
                    klice
                        .iter()
                        .find(|k| dostupny(k.as_str()))
                        .or(klice.first())
                        .cloned()
                };
                let mut watched = vyber();

                // Poprvé se čte hned: první průchod po startu zachytí
                // i to, co běželo, než jsme se začali dívat.
                let mut due = true;
                // Probíhající relace se musí občas potvrdit, i když se
                // v registru nic nehnulo.
                //
                // Relace bez konce se do součtu počítá jen po poslední
                // pozorování (`seen_ts`) — jinak by po pádu aplikace
                // rostla donekonečna. Jenže Windows během hovoru do
                // ConsentStore nic nezapisují, takže se `seen_ts`
                // neposunulo a hodinový hovor přispěl nulou: na jednom
                // řádku pak stálo „Naposledy: právě teď" a vedle
                // „Posledních 30 dnů: nepoužito". Potvrzení jednou za
                // minutu ochranu zachová a živou relaci nechá růst.
                let mut last_refresh = Instant::now();
                const REFRESH: Duration = Duration::from_secs(60);
                while !stop.load(Ordering::SeqCst) {
                    if last_refresh.elapsed() >= REFRESH {
                        last_refresh = Instant::now();
                        due = true;
                    }
                    if due {
                        last_refresh = Instant::now();
                        let running = collector_sec::RunningApps::from_procs(
                            &live.read().expect("live lock poisoned").procs,
                        );
                        let batch: Vec<crate::incidents::PermUseEntry> =
                            collector_sec::permissions(&running)
                                .into_iter()
                                .filter_map(|c| {
                                    let start = c.last_start?;
                                    // Konec zapisujeme JEN tehdy, když ho
                                    // opravdu zapsaly Windows.
                                    //
                                    // `last_used` je maximum ze začátku
                                    // a konce, takže u relace, které konec
                                    // nikdy nedopsal (výpadek napájení,
                                    // BSOD, zaseklý záznam), se rovná
                                    // začátku. Poslat ho jako `stop_ts`
                                    // znamenalo uzavřít relaci na nulovou
                                    // délku a smazat všechen čas, co se
                                    // do ní za hodinu nastřádal — údaj,
                                    // který uživatel minutu předtím viděl
                                    // růst, by spadl na „nepoužito".
                                    // Bez konce zůstane strop na
                                    // posledním pozorování (`seen_ts`),
                                    // což je pravda: dál než tam nevíme.
                                    let konec = match c.last_used {
                                        Some(t) if !c.in_use && t > start => Some(t),
                                        _ => None,
                                    };
                                    Some(crate::incidents::PermUseEntry {
                                        start_ts: start,
                                        stop_ts: konec,
                                        app: c.app,
                                        capability: c.capability,
                                        in_use: c.in_use,
                                    })
                                })
                                .collect();
                        if !batch.is_empty() {
                            let _ = tx.try_send(crate::incidents::StoreMsg::PermUse(batch));
                        }
                    }
                    match watched.as_deref() {
                        // Krátké čekání v cyklu, ne jedno dlouhé.
                        //
                        // RegNotifyChangeKeyValue je jednorázové — po každé
                        // události se stejně musí navázat znovu, takže se
                        // krácením o žádnou změnu nepřijde. Zato vlákno
                        // vyjde ven do dvou sekund od signálu k vypnutí,
                        // a to je tady zásadní: drží kopii kanálu do
                        // zapisovacího vlákna, které bez jejího zahození
                        // nepozná konec. S šedesátivteřinovým čekáním se
                        // služba zastavovala přes tři minuty a padala na
                        // tom instalace.
                        //
                        // `due` hlídá, aby se ConsentStore četl jen když
                        // se opravdu něco změnilo. Číst ho po vypršení
                        // čekání by z událostního sledování udělalo
                        // dotazování dvakrát za sekundu.
                        Some(key) => {
                            let t = Instant::now();
                            due = win_sys::registry::wait_for_change(
                                win_sys::registry::HKEY_USERS,
                                key,
                                true,
                                2_000,
                            );
                            // `false` dřív než za timeout znamená, že klíč
                            // nejde otevřít nebo hlídat (hive se uvolnil) —
                            // wait_for_change v tom případě vrací hned,
                            // bez čekání. Pak počkat a vybrat hive znovu.
                            if !due && t.elapsed() < Duration::from_millis(1_500) {
                                wait_or_stop(&stop, Duration::from_secs(2));
                                watched = vyber();
                                due = watched.as_deref().is_some_and(dostupny);
                            }
                        }
                        // Ještě se nikdo nepřihlásil — počkat a zkusit
                        // to znovu. Jakmile se hive objeví, přečte se
                        // hned: zachytí se i to, co začalo před navázáním.
                        None => {
                            wait_or_stop(&stop, Duration::from_secs(2));
                            watched = vyber();
                            due = watched.as_deref().is_some_and(dostupny);
                        }
                    }
                }
                tracing::info!("sledování oprávnění ukončeno");
            })?
    };
    // Inventář aplikací (v4, SPEC kap. 5): sken na pozadí při startu
    // a pak řídce (6 h); RescanApps ho vyžádá dřív. Nikdy v cyklu.
    let rescan = Arc::new(AtomicBool::new(false));
    let inv_handle = {
        let cleanup = Arc::clone(&cleanup_ipc);
        let obnovovane = Arc::clone(&fs_obnovovane);
        let stop = Arc::clone(&stop);
        let rescan = Arc::clone(&rescan);
        let tx = inv_tx;
        std::thread::Builder::new()
            .name("inventory".into())
            .spawn(move || {
                let _ = win_sys::threading::set_current_thread_below_normal();
                win_sys::threading::omez_vlakno(win_sys::threading::PODIL_TISE);
                // COM pro WIC dekódování PNG log (MSIX ikony).
                win_sys::wic::init_com_for_thread();
                let mut last_scan: Option<Instant> = None;
                // Služba startuje před přihlášením: programy „jen pro mě“
                // jsou vidět, až když se majitel přihlásí.
                let mut ucty = std::collections::BTreeSet::new();
                let mut kontrola = Instant::now();
                while !stop.load(Ordering::SeqCst) {
                    if kontrola.elapsed() >= Duration::from_secs(60) {
                        kontrola = Instant::now();
                        let ted = prihlasene_ucty();
                        if !ted.is_subset(&ucty) {
                            last_scan = None;
                        }
                        ucty = ted;
                        srovnej_svazky(&fs_indexes_janitor, &cleanup, &obnovovane);
                    }
                    let due = last_scan.is_none_or(|t| t.elapsed() > Duration::from_secs(6 * 3600))
                        || rescan.swap(false, Ordering::SeqCst);
                    if due {
                        let t0 = Instant::now();
                        INV_SCANNING.store(true, Ordering::SeqCst);
                        ucty = prihlasene_ucty();
                        let apps = collector_inv::scan();
                        tracing::info!(
                            apps = apps.len(),
                            ms = t0.elapsed().as_millis() as u64,
                            "sken inventáře hotový"
                        );
                        // Seznam do DB HNED, ještě před ikonami. Ikony
                        // trvají další desítky sekund a čekat s nimi
                        // znamenalo, že odinstalovaná aplikace zůstala
                        // v seznamu skoro minutu po tom, co zmizela.
                        let scan: Vec<store::apps::ScanApp> =
                            apps.iter().cloned().map(to_scan_app).collect();
                        match tx.try_send(crate::incidents::StoreMsg::Inventory(scan)) {
                            Ok(()) => {}
                            Err(std::sync::mpsc::TrySendError::Full(_)) => {
                                tracing::warn!("zápis inventáře se nevešel do kanálu");
                            }
                            // Zapisovací vlákno už skončilo: služba se
                            // vypíná a sken doběhl až po něm. Nic se
                            // neztratilo, příští start skenuje znovu —
                            // dřív se to v logu tvářilo jako plný kanál.
                            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                                tracing::debug!("sken inventáře doběhl po zastavení zápisu");
                            }
                        }
                        // Sken skončil tady — ikony se doplňují dál, ale
                        // seznam aplikací už je hotový a UI na něj čeká.
                        INV_SCANNING.store(false, Ordering::SeqCst);
                        // Ikony i pro aplikace, jejichž proces neběží —
                        // z DisplayIcon / zástupce / instalace / MSIX
                        // loga. Jednou na klíč, na BELOW_NORMAL.
                        let lnk_index = build_lnk_index();
                        let app_paths = win_sys::shortcut::all_app_paths();
                        let mut icons_added = 0u32;
                        for app in &apps {
                            if stop.load(Ordering::SeqCst) {
                                break;
                            }
                            let missing = {
                                let m = icon_store_inv.lock().expect("icon cache lock");
                                !matches!(m.get(&app.identity_key), Some(Some(_)))
                            };
                            if !missing {
                                continue;
                            }
                            win_sys::threading::nadech();
                            if let Some(ico) = inventory_icon(app, &lnk_index, &app_paths) {
                                icon_store_inv
                                    .lock()
                                    .expect("icon cache lock")
                                    .insert(app.identity_key.clone(), Some(ico));
                                icons_added += 1;
                            }
                        }
                        tracing::info!(added = icons_added, "ikony inventáře doplněny");
                        last_scan = Some(Instant::now());
                    }
                    // Janitor MFT indexů: nepoužité 5 min → pryč.
                    fs_indexes_janitor.lock().expect("fs index lock").retain(
                        |letter, (idx, last)| {
                            let keep = last.elapsed() < Duration::from_secs(300);
                            if !keep {
                                tracing::info!(
                                    volume = %letter,
                                    entries = idx.len(),
                                    "MFT index uvolněn (nečinnost)"
                                );
                            }
                            keep
                        },
                    );
                    wait_or_stop(&stop, Duration::from_secs(2));
                }
            })?
    };

    // Orchestrátor mutací (v5, SPEC 17): vlastní zapisovací spojení
    // pro synchronní audit; mutace jsou vzácné, busy_timeout stačí.
    let orch = {
        let conn = store::open(&db_path)?;
        let _ = conn.busy_timeout(std::time::Duration::from_millis(2000));
        Arc::new(crate::actions::Orchestrator::new(
            conn,
            Arc::clone(&uvolni_zapis),
            Some(audit_tx),
        ))
    };

    // IPC server (viz `spust_ipc`).
    let ipc_handle = {
        let live = Arc::clone(&live);
        let self_db_path = db_path.clone();
        let cfg_ipc = Arc::clone(&cfg);
        let cfg_path_ipc = cfg_path.clone();
        let db_move_error = Arc::clone(&db_move_error);
        // Read-only spojení pro dotazy historie — čtenář ve WAL režimu
        // neblokuje zapisovací vlákno. Mutex: handler běží ve více
        // obslužných vláknech pipe.
        let read_conn = std::sync::Mutex::new(store::open_readonly(&db_path)?);
        let statics = Arc::clone(&statics);
        let icons = icon_store;
        let rescan_flag = Arc::clone(&rescan);
        let fs_idx = Arc::clone(&fs_indexes);
        let fs_build = Arc::clone(&fs_build_lock);
        let fs_obnov = Arc::clone(&fs_obnovovane);
        let cleanup_state = cleanup_ipc;
        let orch = Arc::clone(&orch);
        // Hardwarový přehled na 5 s (v9) — tepelná kaskáda jde přes WMI.
        let hw_cache: std::sync::Mutex<Option<(Instant, core_types::proc::HardwareReport)>> =
            std::sync::Mutex::new(None);
        // Stav ochrany na 30 s (v9) — SecurityCenter/Defender WMI je drahé.
        let sec_cache: std::sync::Mutex<Option<(Instant, core_types::proc::ProtectionReport)>> =
            std::sync::Mutex::new(None);
        // Ovladače na 5 min (v10) — mění se leda novým hardwarem.
        let drv_cache: std::sync::Mutex<Option<(Instant, core_types::proc::DriversReport)>> =
            std::sync::Mutex::new(None);
        // Účty na 60 s (v9E) — čtení je levné, ale mění se zřídka.
        let users_cache: std::sync::Mutex<Option<(Instant, core_types::proc::UsersReport)>> =
            std::sync::Mutex::new(None);
        // Reverzní DNS (v9, SPEC 12.3): PTR jména se cachují a překládá
        // je vlákno na pozadí — lookup umí blokovat sekundy a obslužné
        // vlákno pipe na něj nesmí čekat. Pamatuje se i neúspěch, ať se
        // tatáž adresa nezkouší dokola (viz `DnsJmeno`).
        use crate::prehled::DnsCache;
        let dns_cache: Arc<std::sync::Mutex<DnsCache>> =
            Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));
        let (dns_tx, dns_rx) = std::sync::mpsc::sync_channel::<std::net::IpAddr>(256);
        {
            let cache = Arc::clone(&dns_cache);
            std::thread::Builder::new()
                .name("rdns".into())
                .spawn(move || {
                    let _ = win_sys::threading::set_current_thread_below_normal();
                    while let Ok(ip) = dns_rx.recv() {
                        let znam = |c: &DnsCache| {
                            c.get(&ip).is_some_and(|j| j.plati(Instant::now()))
                        };
                        if znam(&cache.lock().expect("dns cache lock")) {
                            continue;
                        }
                        let name = win_sys::rdns::preloz(ip);
                        let mut c = cache.lock().expect("dns cache lock");
                        // Strop cache: adres je konečně mnoho, ale po
                        // týdnech běhu by i tak rostla donekonečna.
                        if c.len() >= 4096 {
                            c.clear();
                        }
                        c.insert(ip, crate::prehled::DnsJmeno::new(name, Instant::now()));
                    }
                })?;
        }
        // Dotazy přehledu čtou statisíce řádků; na společném spojení by
        // u toho čekaly všechny ostatní dotazy do historie.
        let prehled_conn = std::sync::Mutex::new(store::open_readonly(&db_path)?);
        let sit_od = store::prehled::sit_od(&prehled_conn.lock().expect("prehled conn lock"));
        let historie_chyba = |e: store::SqlError| Response::Error {
            message: format!("čtení historie selhalo: {e}"),
        };
        let handler: ipc::server::Handler = Arc::new(move |req, klient: &_| match req {
            Request::QueryTopHistory { druh, from, to } => {
                let (_, pamet) = sber_ipc.lock().expect("sber lock").pamet();
                let conn = prehled_conn.lock().expect("prehled conn lock");
                match store::prehled::top_historie(&conn, druh, from, to) {
                    Ok((mut aplikace, mut body)) => {
                        crate::prehled::pridej_top(&mut aplikace, &mut body, &pamet, druh, from, to);
                        Response::TopHistory { aplikace, body }
                    }
                    Err(e) => historie_chyba(e),
                }
            }
            Request::QueryTeploty { from, to } => {
                let conn = prehled_conn.lock().expect("prehled conn lock");
                match store::prehled::teploty(&conn, from, to) {
                    Ok((cpu, gpu, disky)) => Response::Teploty { cpu, gpu, disky },
                    Err(e) => historie_chyba(e),
                }
            }
            Request::QueryNetHistory { identity_key, from, to } => {
                let (pamet_od, pamet) = sber_ipc.lock().expect("sber lock").pamet();
                let conn = prehled_conn.lock().expect("prehled conn lock");
                match store::prehled::sit_historie(&conn, &identity_key, from, to.min(pamet_od - 1))
                {
                    Ok(mut body) => {
                        body.extend(crate::prehled::historie(&pamet, &identity_key, from, to));
                        Response::NetHistory { od: sit_od, body }
                    }
                    Err(e) => historie_chyba(e),
                }
            }
            Request::QueryNetDetail { identity_key, from, to } => {
                let (pamet_od, pamet) = sber_ipc.lock().expect("sber lock").pamet();
                let cile = {
                    let conn = prehled_conn.lock().expect("prehled conn lock");
                    store::prehled::sit_cile(&conn, &identity_key, from, to.min(pamet_od - 1))
                };
                match cile {
                    Ok(mut cile) => {
                        crate::prehled::pridej_cile(&mut cile, &pamet, &identity_key, from, to);
                        // Seznam je pro oči, ne export: dvě stě řádků stačí.
                        cile.truncate(200);
                        let mut cache = dns_cache.lock().expect("dns cache lock");
                        let rows = cile
                            .into_iter()
                            .map(|c| crate::prehled::cil_se_jmenem(c, &mut cache, |ip| { let _ = dns_tx.try_send(ip); }))
                            .collect();
                        Response::NetDetail(rows)
                    }
                    Err(e) => historie_chyba(e),
                }
            }
            Request::QueryNetZive => {
                let (_, pamet) = sber_ipc.lock().expect("sber lock").pamet();
                let (sekund, cile) = crate::prehled::zive(&pamet, unix_now());
                let mut cache = dns_cache.lock().expect("dns cache lock");
                let rows = cile
                    .into_iter()
                    .map(|(key, c)| {
                        (key, crate::prehled::cil_se_jmenem(c, &mut cache, |ip| { let _ = dns_tx.try_send(ip); }))
                    })
                    .collect();
                Response::NetZive(sekund, rows)
            }
            Request::QueryNetMista { from } => {
                let mista = {
                    let conn = prehled_conn.lock().expect("prehled conn lock");
                    store::prehled::sit_mista(&conn, from, 1500)
                };
                match mista {
                    Ok(mista) => {
                        let mut cache = dns_cache.lock().expect("dns cache lock");
                        Response::NetMista(
                            mista
                                .into_iter()
                                .map(|(key, c, ts)| {
                                    (key, crate::prehled::cil_se_jmenem(c, &mut cache, |ip| { let _ = dns_tx.try_send(ip); }), ts)
                                })
                                .collect(),
                        )
                    }
                    Err(e) => historie_chyba(e),
                }
            }
            Request::QueryNetAdresy { adresy, from, to } => {
                // Jedno zařízení má pár adres; víc než pár desítek nikdo
                // poctivě nepotřebuje.
                let ip: Vec<std::net::IpAddr> = adresy.iter().take(32).filter_map(|a| a.parse().ok()).collect();
                let (pamet_od, pamet) = sber_ipc.lock().expect("sber lock").pamet();
                let zdb = {
                    let conn = prehled_conn.lock().expect("prehled conn lock");
                    store::prehled::sit_adresy(&conn, &ip, from, to.min(pamet_od - 1))
                };
                match zdb {
                    Ok((mut body, mut aplikace)) => {
                        let ktere: std::collections::HashSet<String> = ip.iter().map(|i| i.to_string()).collect();
                        body.extend(crate::prehled::historie_adres(&pamet, &ktere, from, to));
                        crate::prehled::pridej_aplikace(&mut aplikace, &pamet, from, to, |c| ktere.contains(&c.adresa));
                        aplikace.sort_by_key(|a| std::cmp::Reverse(a.rx + a.tx));
                        Response::NetAdresy { od: sit_od, body, aplikace }
                    }
                    Err(e) => historie_chyba(e),
                }
            }
            Request::QueryNetApps { from } => {
                let (pamet_od, pamet) = sber_ipc.lock().expect("sber lock").pamet();
                let conn = prehled_conn.lock().expect("prehled conn lock");
                match store::prehled::sit_aplikace(&conn, from, pamet_od - 1) {
                    Ok(mut apps) => {
                        crate::prehled::pridej_aplikace(&mut apps, &pamet, from, i64::MAX, |_| true);
                        Response::NetApps(apps)
                    }
                    Err(e) => historie_chyba(e),
                }
            }
            Request::QueryAppHistory { identity_key, from, to } => {
                let conn = prehled_conn.lock().expect("prehled conn lock");
                match store::prehled::aplikace_historie(&conn, &identity_key, from, to) {
                    Ok(body) => Response::AppHistory(body),
                    Err(e) => historie_chyba(e),
                }
            }
            Request::QueryRecentApps { from } => {
                let conn = prehled_conn.lock().expect("prehled conn lock");
                match store::prehled::nedavne(&conn, from) {
                    Ok(rows) => Response::RecentApps(rows),
                    Err(e) => historie_chyba(e),
                }
            }
            Request::QuerySysInfo => Response::SysInfo(statics.read().expect("statics lock").clone()),
            Request::QueryIcon { identity_key } => {
                // Ikona z cache identity workeru; když ještě není hotová,
                // vrátí None a UI si zkusí znovu (worker ji doplní).
                let ico = icons
                    .lock()
                    .expect("icon cache lock")
                    .get(&identity_key)
                    .cloned()
                    .flatten();
                Response::Icon(ico)
            }
            Request::QueryDetailAt { ts } => {
                let conn = read_conn.lock().expect("read conn lock poisoned");
                match store::history::detail_at(&conn, ts) {
                    Ok(Some((ts, cores, disks, gpu, cpu_temp_c))) => Response::DetailAt {
                        ts,
                        cores,
                        disks,
                        gpu,
                        cpu_temp_c,
                    },
                    Ok(None) => Response::Error {
                        message: "pro tento čas není vzorek v historii".into(),
                    },
                    Err(e) => Response::Error {
                        message: format!("čtení historie selhalo: {e}"),
                    },
                }
            }
            Request::QueryDiskHistory { from, to } => {
                let conn = read_conn.lock().expect("read conn lock poisoned");
                match store::history::disk_history(&conn, from, to) {
                    Ok(points) => Response::DiskHistory(points),
                    Err(e) => Response::Error {
                        message: format!("čtení historie selhalo: {e}"),
                    },
                }
            }
            Request::QueryDiskDny { from, posun_s } => {
                let conn = read_conn.lock().expect("read conn lock poisoned");
                match store::history::disk_dny(&conn, from, posun_s) {
                    Ok(dny) => Response::DiskDny(dny),
                    Err(e) => Response::Error {
                        message: format!("čtení historie selhalo: {e}"),
                    },
                }
            }
            Request::QueryCoreHistory { from, to } => {
                let conn = read_conn.lock().expect("read conn lock poisoned");
                match store::history::core_history(&conn, from, to) {
                    Ok(points) => Response::CoreHistory(points),
                    Err(e) => Response::Error {
                        message: format!("čtení historie selhalo: {e}"),
                    },
                }
            }
            Request::Ping { protocol_version } => pong(protocol_version, started),
            Request::QueryProcs => {
                Response::Procs(live.read().expect("live lock poisoned").procs.clone())
            }
            Request::QuerySystem => {
                Response::System(live.read().expect("live lock poisoned").system.clone())
            }
            // Sebemonitoring (SPEC kap. 2.3): vlastní řádek ze stejného
            // sampleru jako všechny ostatní procesy — žádný speciální kód.
            Request::QuerySelfUsage => {
                let own_pid = std::process::id();
                let live = live.read().expect("live lock poisoned");
                let own = live.procs.iter().find(|p| p.pid == own_pid);
                let db_bytes = db_size_bytes(&self_db_path);
                match own {
                    Some(p) => Response::SelfUsage {
                        cpu_pct: p.cpu_pct,
                        ws_bytes: p.ws_bytes,
                        db_bytes,
                    },
                    None => Response::Error {
                        message: "vlastní proces zatím není ve vzorku".into(),
                    },
                }
            }
            // Kde leží databáze a kam se dá přesunout.
            Request::QueryDbLocation => umisteni_db(&self_db_path, &cfg_ipc, &db_move_error),
            // Změna umístění databáze. Sama se tady nic nestěhuje —
            // databáze je otevřená a hýbat s ní pod rukama by znamenalo
            // přijít o rozepsaný WAL. Zapíše se přání a přesun udělá
            // start služby, kdy ji nikdo nedrží.
            Request::SetDbDir { dir } => {
                uloz_umisteni(&cfg_path_ipc, &dir, &self_db_path, &cfg_ipc, klient)
            }
            // Historie z SQLite (graf do minulosti, stav tasků v čase).
            Request::QuerySystemHistory { from, to } => {
                let conn = read_conn.lock().expect("read conn lock poisoned");
                match store::history::system_history(&conn, from, to) {
                    Ok(points) => Response::SystemHistory(points),
                    Err(e) => Response::Error {
                        message: format!("čtení historie selhalo: {e}"),
                    },
                }
            }
            Request::QueryProcsAt { ts } => {
                let conn = read_conn.lock().expect("read conn lock poisoned");
                match store::history::procs_at(&conn, ts) {
                    Ok(Some((actual, rows))) => Response::ProcsAt { ts: actual, rows },
                    Ok(None) => Response::Error {
                        message: "pro tento čas není vzorek v historii".into(),
                    },
                    Err(e) => Response::Error {
                        message: format!("čtení historie selhalo: {e}"),
                    },
                }
            }
            // Události a incidenty (v3, SPEC kap. 16).
            Request::QueryEvents { from, to } => {
                let conn = read_conn.lock().expect("read conn lock poisoned");
                match store::events::events_in(&conn, from, to) {
                    Ok(rows) => Response::Events(
                        rows.into_iter()
                            .map(|e| core_types::proc::EventRow {
                                id: e.id,
                                ts: e.ts,
                                kind: e.kind,
                                pid: e.pid,
                                detail: e.detail,
                            })
                            .collect(),
                    ),
                    Err(e) => Response::Error {
                        message: format!("čtení událostí selhalo: {e}"),
                    },
                }
            }
            // Inventář aplikací (v4, SPEC kap. 5).
            Request::QueryApps => {
                let conn = read_conn.lock().expect("read conn lock poisoned");
                match store::apps::list_apps(&conn) {
                    Ok(mut rows) => {
                        // Instalační cesty pro rozpoznání antiviru — jedním
                        // dotazem, dokud držíme spojení.
                        let instalace = store::apps::install_paths(&conn).unwrap_or_default();
                        drop(conn);
                        // Jestli odinstalátor na disku je, ví jen registr
                        // + disk. Index se čte JEDNOU pro celý inventář —
                        // ptát se zvlášť za každou z pěti stovek aplikací
                        // by znamenalo projít registr pětsetkrát.
                        let idx = validate::uninstall_index(klient.sid().as_deref());
                        // Antiviry ze Security Center (drží se minutu —
                        // WMI by jinak zdrželo každý výpis programů).
                        let bezpecnost = validate::security_dirs();
                        let antiviry: std::collections::HashSet<&str> = instalace
                            .iter()
                            .filter(|(_, path)| {
                                let p =
                                    path.trim_end_matches(char::from(92u8)).to_ascii_lowercase();
                                // Kořen svazku nebo Program Files by
                                // „obsahoval" každý antivir.
                                p.matches(char::from(92u8)).count() >= 2
                                    && bezpecnost.iter().any(|d| {
                                        d == &p
                                            || (d.starts_with(&p)
                                                && d.as_bytes().get(p.len()) == Some(&b'\\'))
                                    })
                            })
                            .map(|(k, _)| k.as_str())
                            .collect();
                        for r in rows.iter_mut() {
                            let key = r.display_name.trim().to_ascii_lowercase();
                            let info = idx.get(&key);
                            r.uninstaller_missing = match info {
                                // Záznam v registru je, ale binárka chybí.
                                Some(validate::UninstallInfo { exe: Some(exe), .. }) => {
                                    !validate::odinstalator_na_disku(exe)
                                }
                                // Záznam bez odinstalačního příkazu.
                                Some(_) => true,
                                // Aplikace v Uninstall klíčích vůbec není
                                // (Store aplikace) — tam se úklid nenabízí.
                                None => false,
                            };
                            r.no_remove = info.is_some_and(|i| i.no_remove);
                            r.is_update = info.is_some_and(|i| i.is_update)
                                || (r.kind == "desktop"
                                    && validate::is_update_entry(&r.display_name, None, None));
                            r.system_package = r.kind == "msix"
                                && r.identity_key
                                    .strip_prefix("msix:")
                                    .is_some_and(win_sys::msix::is_system_family);
                            r.security_product = antiviry.contains(r.identity_key.as_str());
                        }
                        Response::Apps(rows)
                    }
                    Err(e) => Response::Error {
                        message: format!("čtení inventáře selhalo: {e}"),
                    },
                }
            }
            Request::QueryAppMap { identity_key } => {
                let conn = read_conn.lock().expect("read conn lock poisoned");
                match store::apps::app_map(&conn, &identity_key) {
                    Ok(mut rows) => {
                        jen_viditelne(&mut rows, klient);
                        Response::AppMap(rows)
                    }
                    Err(e) => Response::Error {
                        message: format!("čtení mapy souborů selhalo: {e}"),
                    },
                }
            }
            // Lazy velikosti (SPEC 5.2): spočítat teď, vrátit čerstvé,
            // uložit do cache přes zapisovací vlákno. Pomalé — ale
            // on-demand na výslovnou žádost UI, v obslužném vlákně
            // klienta, sběr dat to neblokuje.
            Request::ComputeAppSizes { identity_key } => {
                let map = {
                    let conn = read_conn.lock().expect("read conn lock poisoned");
                    store::apps::app_map(&conn, &identity_key)
                };
                match map {
                    Ok(mut rows) => {
                        jen_viditelne(&mut rows, klient);
                        let now = unix_now();
                        for p in rows.iter_mut() {
                            if p.role == "registry" {
                                continue;
                            }
                            let size = collector_inv::dir_size(&p.path);
                            p.size_bytes = Some(size);
                            p.size_ts = Some(now);
                            let _ = size_tx.try_send(crate::incidents::StoreMsg::PathSize {
                                identity_key: identity_key.clone(),
                                path: p.path.clone(),
                                size_bytes: size,
                                ts: now,
                            });
                        }
                        Response::AppMap(rows)
                    }
                    Err(e) => Response::Error {
                        message: format!("čtení mapy souborů selhalo: {e}"),
                    },
                }
            }
            Request::RescanApps => {
                rescan_flag.store(true, Ordering::SeqCst);
                Response::Ack
            }
            // Stav skenu — UI podle razítka pozná, že „Obnovit" doběhlo.
            Request::QueryInvStatus => Response::InvStatus {
                scanning: INV_SCANNING.load(Ordering::SeqCst),
                last_scan_ts: INV_WRITTEN_TS.load(Ordering::SeqCst),
            },
            // Svazky + zdraví disků (v4C, SPEC 11.1).
            Request::QueryVolumes => {
                let volumes = win_sys::volumes::volumes()
                    .into_iter()
                    .map(|v| core_types::proc::VolumeRow {
                        letter: v.letter,
                        label: v.label,
                        fs: v.fs,
                        total_bytes: v.total_bytes,
                        free_bytes: v.free_bytes,
                        fixed: v.fixed,
                        disk_index: v.disk_index,
                    })
                    .collect();
                let health = zdravi_disku(&statics.read().expect("statics lock"));
                Response::Volumes { volumes, health }
            }
            // Hardwarový přehled (v9, SPEC kap. 15). Tepelná kaskáda
            // sahá na WMI, takže se výsledek 5 s cachuje — SPEC 15.2
            // říká jasně: po sekundách, ne v sekundovém cyklu.
            Request::QueryHardware => {
                win_sys::wic::init_com_for_thread();
                let mut cache = hw_cache.lock().expect("hw cache lock");
                let fresh = cache
                    .as_ref()
                    .is_some_and(|(t, _): &(Instant, _)| t.elapsed() < Duration::from_secs(5));
                if !fresh {
                    let volumes = win_sys::volumes::volumes()
                        .into_iter()
                        .filter(|v| v.fixed)
                        .map(|v| core_types::proc::VolumeRow {
                            letter: v.letter,
                            label: v.label,
                            fs: v.fs,
                            total_bytes: v.total_bytes,
                            free_bytes: v.free_bytes,
                            fixed: v.fixed,
                            disk_index: v.disk_index,
                        })
                        .collect();
                    let health = zdravi_disku(&statics.read().expect("statics lock"));
                    let n = statics.read().expect("statics lock").logical_cores.max(1) as usize;
                    let rep = collector_hw::report(n, health, volumes, unix_now());
                    *cache = Some((Instant::now(), rep));
                }
                match cache.as_ref() {
                    Some((_, rep)) => Response::Hardware(rep.clone()),
                    None => Response::Error {
                        message: "hardwarový přehled se nepodařilo sestavit".into(),
                    },
                }
            }
            // Index svazku do paměti: uložený z disku, nebo postavený
            // z MFT. UI si tím ohřívá index při otevření vyhledávání,
            // ať uživatel nečeká, až dopíše dotaz.
            Request::BuildFileIndex { letter } => {
                match zajisti_index(&fs_idx, &fs_build, &cleanup_state, &fs_obnov, letter) {
                    Ok(idx) => Response::IndexInfo {
                        letter,
                        entries: idx.len() as u64,
                    },
                    Err(message) => Response::Error { message },
                }
            }
            Request::SearchFiles {
                letter,
                query,
                limit,
            } => {
                // Index nemusí být v paměti: janitor ho po pěti
                // minutách nečinnosti uvolní. Dřív se v takovém případě
                // vracela chyba, UI ji spolklo a hledání na tom svazku
                // od té chvíle tvrdilo „nic se nenašlo" — napořád.
                // Teď se index obstará na místě, přednostně z disku.
                match zajisti_index(&fs_idx, &fs_build, &cleanup_state, &fs_obnov, letter) {
                    Ok(idx) => {
                        let mut profily = crate::profily::Profily::new(|p| klient.smi_vypsat(p));
                        let rows = hledej(&idx, &query, limit.min(300) as usize, &mut profily)
                            .into_iter()
                            .map(|h| {
                                // Velikost jen u souborů (metadata je levné
                                // pro pár set nálezů).
                                let size = (h.attrs & fs_index::ATTR_DIR == 0)
                                    .then(|| std::fs::metadata(&h.path).ok().map(|m| m.len()))
                                    .flatten();
                                core_types::proc::FileHit {
                                    path: h.path,
                                    name: h.name,
                                    attrs: h.attrs,
                                    size_bytes: size,
                                }
                            })
                            .collect();
                        Response::Files(rows)
                    }
                    Err(message) => Response::Error { message },
                }
            }
            // Duplicity (v4D, SPEC 11.3) — pomalé, on-demand, jen čte.
            Request::FindDuplicates { root, min_size } => {
                let mut profily = crate::profily::Profily::new(|p| klient.smi_vypsat(p));
                // Plná cesta: `C:\.\Users\…` by jinak filtr minula. Do cizího
                // profilu se ani nechodí.
                let groups = match win_sys::fspath::je_mistni_cesta(&root)
                    .then(|| win_sys::fspath::full_long_path(&root))
                    .flatten()
                {
                    Some(r) if profily.smi(&r) => {
                        fs_index::find_duplicates(&r, min_size.max(1), 200_000)
                    }
                    _ => Vec::new(),
                };
                Response::Duplicates(
                    profily.skupiny(groups.into_iter().map(|g| (g.size, g.paths)).collect()),
                )
            }
            // Síť (v9, SPEC kap. 12): snapshot spojení + identita ze
            // sampleru. PTR jména jdou z cache; neznámé adresy se
            // zařadí resolveru na pozadí — pipe vlákno NIKDY nečeká
            // na DNS (lookup umí blokovat sekundy).
            Request::QueryNetwork => {
                let conns = win_sys::conns::snapshot();
                for ip in collector_net::addrs_to_resolve(&conns) {
                    let known = dns_cache
                        .lock()
                        .expect("dns cache lock")
                        .get(&ip)
                        .is_some_and(|j| j.plati(Instant::now()));
                    if !known {
                        let _ = dns_tx.try_send(ip);
                    }
                }
                let mut rows = {
                    let live = live.read().expect("live lock poisoned");
                    let by_pid: std::collections::HashMap<u32, &core_types::proc::ProcRow> =
                        live.procs.iter().map(|p| (p.pid, p)).collect();
                    let cache = dns_cache.lock().expect("dns cache lock");
                    collector_net::per_app(
                        &conns,
                        |pid| {
                            by_pid.get(&pid).map(|p| collector_net::Owner {
                                identity_key: p.identity_key.clone(),
                                app_name: p.app_name.clone(),
                                publisher: p.publisher.clone(),
                            })
                        },
                        |ip| cache.get(&ip).and_then(|j| j.jmeno.clone()),
                    )
                };
                // Trafik za poslední sekundu (ETW) — součet přes
                // unikátní PIDy skupiny.
                {
                    let rates = net_rates.lock().expect("net rates lock");
                    for row in &mut rows {
                        let pids: std::collections::HashSet<u32> =
                            row.conns.iter().map(|c| c.pid).collect();
                        for pid in pids {
                            if let Some((rx, tx)) = rates.get(&pid) {
                                row.rx_bps += rx;
                                row.tx_bps += tx;
                            }
                        }
                    }
                }
                Response::Network(rows)
            }
            // Security (v9, SPEC kap. 13): ochrana + oprávnění.
            // Ochrana jde přes WMI (drahé) → cache 30 s; oprávnění
            // jsou registr (levné) → vždy čerstvá, kvůli živé tečce
            // „používá kameru právě teď".
            Request::QuerySecurity => {
                win_sys::wic::init_com_for_thread();
                let mut cache = sec_cache.lock().expect("sec cache lock");
                let fresh = cache
                    .as_ref()
                    .is_some_and(|(t, _): &(Instant, _)| t.elapsed() < Duration::from_secs(30));
                if !fresh {
                    *cache = Some((Instant::now(), collector_sec::protection()));
                }
                let protection = cache.as_ref().map(|(_, p)| p.clone()).unwrap_or_default();
                Response::Security(core_types::proc::SecurityReport {
                    protection,
                    // Křížová kontrola se sampleru: co neběží, mikrofon
                    // držet nemůže (viz collector_sec::RunningApps).
                    permissions: collector_sec::permissions(
                        &collector_sec::RunningApps::from_procs(
                            &live.read().expect("live lock poisoned").procs,
                        ),
                    ),
                })
            }
            // Účty (v9E): kdo na tomhle počítači je a kdo je správce.
            //
            // Cache na 60 s: čtení místní databáze účtů je levné, ale
            // účty se během minuty nemění a UI se ptá při každém
            // otevření sekce. Přihlášeného uživatele doplňuje UI —
            // služba běží jako SYSTEM a o relaci uživatele neví.
            // Historie použití oprávnění (v9D). Čte se z NAŠÍ databáze,
            // ne z registru — ConsentStore drží jen poslední sezení.
            // Součty použití za období pro všechna oprávnění najednou.
            Request::QueryPermUseTotals { days } => {
                let now = unix_now();
                let from = now - (days.max(1) as i64) * 86_400;
                match store::open_readonly(&db_path) {
                    Ok(c) => Response::PermUseTotals(
                        store::permuse::totals(&c, from, now).unwrap_or_default(),
                    ),
                    Err(e) => Response::Error {
                        message: format!("databáze nedostupná: {e}"),
                    },
                }
            }
            Request::QueryPermUse {
                app,
                capability,
                days,
            } => {
                let now = unix_now();
                let from = now - (days.max(1) as i64) * 86_400;
                match store::open_readonly(&db_path) {
                    Ok(c) => {
                        let sessions = store::permuse::history(&c, &app, &capability, 200)
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|s| s.stop_ts.unwrap_or(now) >= from)
                            .map(|s| core_types::proc::PermUseRow {
                                start_ts: s.start_ts,
                                stop_ts: s.stop_ts,
                            })
                            .collect();
                        let total_s = store::permuse::total_seconds(&c, &app, &capability, from, now)
                            .unwrap_or(0);
                        Response::PermUse { sessions, total_s }
                    }
                    Err(e) => Response::Error {
                        message: format!("databáze nedostupná: {e}"),
                    },
                }
            }
            // Ovladače (v10): seskupené po zařízeních, s cache na 5 minut.
            // SetupAPI je rychlé, ale seznam se mezi dvěma pohledy nezmění
            // — leda by uživatel zrovna zapojil nový hardware.
            // Stav sběru — odpověď na „služba běží, ale nic tu není".
            // Pády, které mají uložené Windows (SPEC kap. 16).
            //
            // Čte se z protokolu událostí na dotaz, ne v cyklu — je to
            // historie, ne živá metrika. Soupis ovladačů se přidává
            // proto, aby šlo místo „nvwgf2umx.dll" říct, ke kterému
            // ovladači ten modul patří a jak je starý.
            Request::QueryCrashReports { limit } => {
                let drivers: Vec<(String, String)> = collector_drv::report()
                    .drivers
                    .into_iter()
                    .map(|d| {
                        let popis = format!(
                            "{} od {}{}",
                            d.device,
                            if d.provider.is_empty() { "neznámého výrobce" } else { &d.provider },
                            if d.version.is_empty() {
                                String::new()
                            } else {
                                format!(", verze {}", d.version)
                            }
                        );
                        (d.inf.clone(), popis)
                    })
                    .collect();

                let crashes = collector_crash::report::app_crashes(limit.min(200) as usize);
                // Opakování se počítá napříč celým načteným seznamem —
                // „stalo se to pošesté" je silnější informace než jeden pád.
                let mut counts: std::collections::HashMap<(String, String), u32> =
                    std::collections::HashMap::new();
                for c in &crashes {
                    *counts
                        .entry((c.app.clone(), c.module.clone()))
                        .or_default() += 1;
                }
                Response::CrashReports(
                    crashes
                        .iter()
                        .map(|c| {
                            let (summary, detail) =
                                collector_crash::report::describe(c, &drivers);
                            core_types::proc::CrashReportRow {
                                ts: c.ts,
                                app: c.app.clone(),
                                module: c.module.clone(),
                                repeats: counts
                                    .get(&(c.app.clone(), c.module.clone()))
                                    .copied()
                                    .unwrap_or(1),
                                summary,
                                detail,
                                raw: c.raw.clone(),
                            }
                        })
                        .collect(),
                )
            }
            // Výpisy paměti k jednomu incidentu (SPEC kap. 16).
            //
            // Čte to služba, ne UI: do C:\Windows\Minidump a do profilů
            // ostatních uživatelů běžný účet nevidí. Čtení je jednorázové
            // na kliknutí, ne v cyklu — soubory mají desítky MB.
            Request::QueryIncidentDumps {
                app,
                ts,
                dump_path,
            } => {
                let explicit = (!dump_path.is_empty()).then_some(dump_path.as_str());
                let text = collector_crash::dump::dumps_for(&app, ts, explicit, 600);
                let mut profily = crate::profily::Profily::new(|p| klient.smi_vypsat(p));
                Response::IncidentDumps(profily.vypisy(&text))
            }
            Request::QueryCollectorHealth => {
                let slot = live.read().expect("live lock poisoned");
                Response::CollectorHealth(core_types::proc::CollectorHealth {
                    proc_count: slot.procs.len() as u32,
                    last_sample_ts: slot.last_ts,
                    uptime_s: started.elapsed().as_secs(),
                    degraded: slot.degraded.clone(),
                    log_path: log_dir_for_health(),
                })
            }
            Request::QueryDrivers => {
                let mut cache = drv_cache.lock().expect("drv cache lock");
                let fresh = cache
                    .as_ref()
                    .is_some_and(|(t, _): &(Instant, _)| t.elapsed() < Duration::from_secs(300));
                if !fresh {
                    *cache = Some((Instant::now(), collector_drv::report()));
                }
                Response::Drivers(cache.as_ref().map(|(_, r)| r.clone()).unwrap_or_default())
            }
            Request::QueryUsers => {
                let mut cache = users_cache.lock().expect("users cache lock");
                let fresh = cache
                    .as_ref()
                    .is_some_and(|(t, _): &(Instant, _)| t.elapsed() < Duration::from_secs(60));
                if !fresh {
                    *cache = Some((Instant::now(), collector_users::report()));
                }
                Response::Users(cache.as_ref().map(|(_, r)| r.clone()).unwrap_or_default())
            }
            // Připojení (v9): adaptéry + IP konfigurace + WiFi.
            // Jen čtení — WiFi sken se nevyvolává, čte se cache systému.
            Request::QueryConnection => {
                let adapters = win_sys::ipcfg::adapters()
                    .into_iter()
                    .map(|a| core_types::proc::NetAdapterRow {
                        name: a.name,
                        description: a.description,
                        mac: a.mac,
                        kind: a.kind.to_string(),
                        up: a.up,
                        link_mbps: a.link_mbps,
                        ips: a.ips.iter().map(|i| i.to_string()).collect(),
                        gateways: a.gateways.iter().map(|i| i.to_string()).collect(),
                        dns: a.dns.iter().map(|i| i.to_string()).collect(),
                        dhcp: a.dhcp,
                    })
                    .collect();
                let (ifaces, networks) = win_sys::wlan::snapshot();
                let wifi_connection = ifaces.iter().find_map(|i| {
                    i.connection
                        .as_ref()
                        .map(|c| core_types::proc::WifiNetworkRow {
                            ssid: c.ssid.clone(),
                            signal_pct: c.signal_pct,
                            secured: c.secured,
                            connected: true,
                        })
                });
                Response::Connection(core_types::proc::ConnectionReport {
                    adapters,
                    wifi_present: !ifaces.is_empty(),
                    wifi_connection,
                    wifi_networks: networks
                        .into_iter()
                        .map(|n| core_types::proc::WifiNetworkRow {
                            ssid: n.ssid,
                            signal_pct: n.signal_pct,
                            secured: n.secured,
                            connected: n.connected,
                        })
                        .collect(),
                })
            }
            // Kdo drží soubory (v8, SPEC 18.1) — čistě čtecí dotaz na
            // Restart Manager; nic se neukončuje.
            Request::QueryHolders { paths } => match win_sys::rm::holders(&{
                // Restart Manager cestu otevře pod SYSTEM: na síť ani do
                // cizího profilu nesmí.
                let mut profily = crate::profily::Profily::new(|p| klient.smi_vypsat(p));
                let mut paths = paths;
                paths.truncate(256);
                paths.retain(|p| win_sys::fspath::je_mistni_cesta(p) && profily.smi(p));
                paths
            }) {
                Ok(hs) => Response::Holders(
                    hs.into_iter()
                        .map(|h| core_types::proc::HolderRow {
                            pid: h.pid,
                            name: h.name,
                            kind: h.kind.as_str().to_string(),
                            service: h.service,
                        })
                        .collect(),
                ),
                Err(e) => Response::Error {
                    message: format!("Restart Manager selhal: {e}"),
                },
            },
            // Co po aplikaci zbylo (v8, SPEC 5.3): mapa souborů proti
            // disku. Čistě čtecí — mazání je samostatné rozhodnutí.
            Request::QueryLeftovers { identity_key } => {
                let map = {
                    let conn = read_conn.lock().expect("read conn lock poisoned");
                    store::apps::app_map(&conn, &identity_key)
                };
                match map {
                    Ok(mut rows) => {
                        jen_viditelne(&mut rows, klient);
                        let paths: Vec<String> = rows.into_iter().map(|p| p.path).collect();
                        Response::Leftovers(actor_app::leftovers(&paths))
                    }
                    Err(e) => Response::Error {
                        message: format!("čtení mapy souborů selhalo: {e}"),
                    },
                }
            }
            // Odinstalace krok 2: znovu zvalidovat a vydat příkaz —
            // spustí ho UI ve své relaci, ne služba (session 0).
            Request::AuthorizeUninstall { plan_id } => match orch.authorize_uninstall(klient.sid().as_deref(), plan_id) {
                Ok((command, audit_id)) => Response::UninstallAuthorized { command, audit_id },
                Err(res) => Response::ActionResult(res),
            },
            // Odinstalace krok 3: odinstalátor doběhl — ověřit registr
            // a doplnit výsledek k auditu.
            Request::ReportUninstall {
                audit_id,
                identity_key,
                detail,
            } => Response::ActionResult(orch.report_uninstall(
                klient.sid().as_deref(),
                audit_id,
                &identity_key,
                &detail,
            )),
            // Mazání krok 2 (v11): znovu zvalidovat a vydat ověřené
            // cesty — do koše je přesune UI pod účtem uživatele.
            Request::AuthorizeDelete { plan_id } => match orch.authorize_delete(klient.sid().as_deref(), plan_id) {
                Ok((paths, audit_id)) => Response::DeleteAuthorized { paths, audit_id },
                Err(res) => Response::ActionResult(res),
            },
            // Mazání krok 3: UI přesun dokončilo — ověřit disk a doplnit
            // výsledek k auditu.
            Request::ReportDelete {
                audit_id,
                ok,
                recycled,
                detail,
            } => Response::ActionResult(orch.report_delete(
                klient.sid().as_deref(),
                audit_id,
                ok,
                recycled,
                &detail,
            )),
            // Stav auto-úklidu (v4E) — progres indexace + výsledek.
            Request::QueryCleanup => {
                let (indexing, running, report) = {
                    let c = cleanup_state.lock().expect("cleanup lock");
                    (c.indexing.clone(), c.running, c.report.clone())
                };
                let mut profily = crate::profily::Profily::new(|p| klient.smi_vypsat(p));
                Response::Cleanup {
                    indexing,
                    running,
                    report: report.map(|r| profily.rozbor(r)),
                }
            }
            // Smazání VLASTNÍHO záznamu incidentu (žádná mutace OS).
            Request::DeleteIncident { id } => {
                let _ = size_tx.try_send(crate::incidents::StoreMsg::DeleteIncident(id));
                Response::Ack
            }
            // ── Mutační cesta (v5, SPEC 17) — vše přes orchestrátor,
            // nic se nespustí bez Verdict::Allow z validate/.
            Request::ToggleAction { action } => {
                Response::ActionResult(orch.toggle(klient.sid().as_deref(), action))
            }
            // Jestli soubor v cizím profilu je, se z odpovědi nepozná.
            Request::PlanAction { action: action @ core_types::action::Action::DeleteFiles { .. } }
                if !smi_na_soubory(&action, klient) =>
            {
                Response::ActionResult(orch.zamitni(&action, "do cizího profilu Windows tenhle účet nepustí"))
            }
            Request::PlanAction { action } => match orch.plan(klient.sid().as_deref(), action) {
                Ok(plan) => Response::PlanReady(plan),
                Err(result) => Response::ActionResult(result),
            },
            Request::ExecuteAction { plan_id } => {
                Response::ActionResult(orch.execute(klient.sid().as_deref(), plan_id))
            }
            // Startup položky (v6): čtení 6 backendů + spárování
            // s aplikací z inventáře (přes .exe cestu).
            Request::QueryStartup => {
                // Task Scheduler jde přes COM — obslužné vlákno pipe
                // ho musí mít inicializované (idempotentní).
                win_sys::wic::init_com_for_thread();
                let items = collector_boot::scan(klient.sid().as_deref());
                let conn = read_conn.lock().expect("read conn lock poisoned");
                let apps = store::apps::list_apps(&conn).unwrap_or_default();
                // Instalační cesty aplikací pro párování. Obecné kořeny
                // (Windows, System32, Program Files) se vyhazují —
                // jinak by „vlastnily“ půlku systému.
                let too_generic = |p: &str| {
                    let depth = p.matches('\\').count();
                    depth < 2
                        || matches!(
                            p,
                            r"c:\windows"
                                | r"c:\windows\system32"
                                | r"c:\windows\syswow64"
                                | r"c:\program files"
                                | r"c:\program files (x86)"
                                | r"c:\programdata"
                        )
                };
                let maps: Vec<(String, Vec<String>)> = apps
                    .iter()
                    .map(|a| {
                        let paths = store::apps::app_map(&conn, &a.identity_key)
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|p| p.role == "install")
                            .map(|p| p.path.to_lowercase())
                            .filter(|p| !too_generic(p))
                            .collect();
                        (a.identity_key.clone(), paths)
                    })
                    .collect();
                drop(conn);
                // Vlastník souboru se pro tentýž svchost.exe ptá disku
                // za stovky služeb — memo drží odpovědi po dobu jednoho
                // skenu, jinak by se stejná cesta zjišťovala pořád dokola.
                let mut owners = validate::OwnerMemo::new();
                // Adresáře antivirů ze Security Center (drží se minutu).
                let bezpecnost = validate::security_dirs();
                let rows = items
                    .into_iter()
                    .map(|it| {
                        // Verdikt „patří Windows" počítá validační vrstva,
                        // aby UI i zákaz přepnutí viděly TOTÉŽ rozhodnutí.
                        // Antivir se nepřepíná taky — vypíná se ve svém
                        // nastavení; vrstva přepnutí stejně odmítne.
                        let system_reason = validate::system_startup_reason(
                            &it.id,
                            Some(&it.command),
                            Some(&mut owners),
                        )
                        .or_else(|| {
                            validate::security_startup_reason(
                                &it.id,
                                Some(&it.command),
                                &bezpecnost,
                            )
                        });
                        // Aplikace, pod jejíž instalační cestu .exe spadá.
                        // Nejdelší SHODNÝ prefix vyhrává (nejspecifičtější
                        // instalace, ne aplikace s nejdelší cestou vůbec).
                        let key = it.exe_path.as_ref().and_then(|exe| {
                            let lc = exe.to_lowercase();
                            maps.iter()
                                .filter_map(|(k, paths)| {
                                    paths
                                        .iter()
                                        .filter(|p| {
                                            lc.starts_with(p.as_str())
                                                && lc.as_bytes().get(p.len()) == Some(&b'\\')
                                        })
                                        .map(|p| p.len())
                                        .max()
                                        .map(|len| (k.clone(), len))
                                })
                                .max_by_key(|(_, len)| *len)
                                .map(|(k, _)| k)
                        });
                        let app = key
                            .as_ref()
                            .and_then(|k| apps.iter().find(|a| &a.identity_key == k));
                        // Vlastní služba: přepínač se nenabízí.
                        // Validační vrstva by ho stejně odmítla
                        // a nefunkční ovladač je horší než žádný.
                        let vlastni = it.id.eq_ignore_ascii_case("service|syswatch");
                        let je_system = system_reason.is_some();
                        let duvod = system_reason.or_else(|| {
                            vlastni.then(|| {
                                "Tohle je sám Winsent. Jeho automatický start se odsud \
                                 nepřepíná — bez něj by po restartu počítače přestal sbírat \
                                 historii i incidenty."
                                    .to_string()
                            })
                        })
                        .or_else(|| {
                            // RunOnce nemá přepínač, protože ho Windows
                            // nečtou ze StartupApproved. Bez vlastního
                            // důvodu UI sáhlo po obecném „systémová
                            // položka" a aktualizátor třetí strany se
                            // tvářil jako součást Windows.
                            matches!(
                                it.source,
                                collector_boot::Source::RunOnceUser
                                    | collector_boot::Source::RunOnceMachine
                            )
                            .then(|| {
                                "Spustí se jen jednou při příštím přihlášení. Windows \
                                 u položek RunOnce vypnutí nepodporují."
                                    .to_string()
                            })
                        });
                        let toggleable = it.source.toggleable() && !je_system && !vlastni;
                        // Varování má smysl jen tam, kde přepínač je.
                        let caution = toggleable
                            .then(|| validate::startup_caution(&it.id, Some(&it.command)))
                            .flatten();
                        core_types::proc::StartupRow {
                            id: it.id,
                            name: it.name,
                            source: it.source.as_str().to_string(),
                            command: it.command,
                            enabled: it.enabled,
                            running: it.running,
                            toggleable,
                            system: je_system,
                            system_reason: duvod,
                            identity_key: key,
                            app_name: app.map(|a| a.display_name.clone()),
                            publisher: app.and_then(|a| a.publisher.clone()),
                            caution,
                        }
                    })
                    .collect();
                Response::Startup(rows)
            }
            Request::QueryAudit { limit } => {
                let conn = read_conn.lock().expect("read conn lock poisoned");
                match store::audit::recent(&conn, limit.min(500)) {
                    Ok(mut rows) => {
                        // Jména smazaných souborů patří jejich majiteli.
                        let mut profily = crate::profily::Profily::new(|p| klient.smi_vypsat(p));
                        for r in rows.iter_mut().filter(|r| r.action == "delete") {
                            if !profily.smi(&r.target) {
                                r.target = "soubor jiného účtu".into();
                                r.deny_reason = None;
                                r.reversible = None;
                            }
                        }
                        Response::Audit(rows)
                    }
                    Err(e) => Response::Error {
                        message: format!("čtení auditu selhalo: {e}"),
                    },
                }
            }
            Request::QueryIncidents { limit } => {
                let conn = read_conn.lock().expect("read conn lock poisoned");
                match store::events::recent_incidents(&conn, limit.min(500)) {
                    Ok(rows) => Response::Incidents(
                        rows.into_iter()
                            .map(|i| core_types::proc::IncidentRow {
                                id: i.id,
                                ts: i.ts,
                                kind: i.kind,
                                identity_key: i.identity_key,
                                culprit: i.culprit,
                                detail: i.detail,
                                window_from: i.window_from,
                                window_to: i.window_to,
                            })
                            .collect(),
                    ),
                    Err(e) => Response::Error {
                        message: format!("čtení incidentů selhalo: {e}"),
                    },
                }
            }
        });
        match ipc_handle {
            // Server už běží (čekalo se na databázi), stačí doplnit handler.
            Some(h) => {
                let _ = plny.set(handler);
                h
            }
            None => spust_ipc(sluzba, handler, Arc::clone(&stop))?,
        }
    };

    // Heartbeat — v0 jediná „práce“ démona. Interval čte z configu
    // při každém kole, takže hot-reload se projeví hned.
    let mut last_beat_log: Option<u64> = None;
    while !stop.load(Ordering::SeqCst) {
        let interval = {
            let cfg = cfg.read().expect("config lock poisoned");
            Duration::from_millis(cfg.heartbeat_ms.max(100))
        };
        // Do souboru jednou za minutu, ne každou sekundu.
        //
        // Heartbeat má dokázat, že vlákno žije; k tomu stačí zápis
        // jednou za čas. Sekundový rytmus dělal 86 400 řádků denně,
        // takže se protokol o běhu (strop 8 MB) přetáčel dřív, než
        // bylo možné dohledat, co se dělo — a při hledání problému
        // tak zmizelo právě to, kvůli čemu se do něj kouká.
        let up = started.elapsed().as_secs();
        if last_beat_log.is_none_or(|t| up.saturating_sub(t) >= 60) {
            last_beat_log = Some(up);
            tracing::info!(uptime_s = up, "žiju");
        } else {
            tracing::debug!(uptime_s = up, "žiju");
        }
        wait_or_stop(&stop, interval);
    }

    // Úklid: probudit IPC server z blokujícího čekání a počkat na vlákna.
    tracing::info!("zastavuji démona");
    // Na inventář se čeká; ať nedobíhá přibrzděný.
    win_sys::threading::ukonci_praci();
    ipc::server::wake();
    let _ = ipc_handle.join();
    let _ = sampler_handle.join();
    let _ = inv_handle.join();
    // Hlídač oprávnění drží kopii kanálu do zapisovacího vlákna —
    // bez jeho dojetí by store_handle.join() níž čekal marně.
    let _ = permwatch_handle.join();
    // Úklidová analýza se ZÁMĚRNĚ nejoinuje: běží minuty (hashování
    // duplicit, průchod stromem) a čekání na ni by protahovalo vypnutí
    // služby o celou tu dobu — SCM by hlásil Stopped, ale proces by
    // dál držel binárku. Nedopočítaný výsledek se neukládá a zahodit
    // ho při vypnutí nic nestojí. Vlákno skončí s procesem.
    drop(cleanup_handle);
    let _ = store_handle.join();
    tracing::info!("démon ukončen čistě");
    Ok(())
}

/// Zdraví disků, jak ho naposledy přečetlo vlákno „disky". Dotazy z UI
/// čtou jen tohle: pomalý nebo zaseknutý disk je nezdrží.
static DISKY: std::sync::Mutex<Vec<core_types::proc::DiskHealthRow>> = std::sync::Mutex::new(Vec::new());

/// Zdraví disků pro odpověď; do prvního přečtení aspoň jejich jména.
fn zdravi_disku(statics: &core_types::proc::StaticInfo) -> Vec<core_types::proc::DiskHealthRow> {
    let disky = DISKY.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if !disky.is_empty() {
        return disky;
    }
    statics
        .disks
        .iter()
        .map(|d| core_types::proc::DiskHealthRow {
            index: d.index,
            model: d.model.clone(),
            bez_smart: "ještě se čte".into(),
            ..Default::default()
        })
        .collect()
}

/// Zdraví a teploty disků jednou za půl minuty na vlastním vlákně, ať
/// pomalý disk nezdrží sampler. Teploty jdou i do historie (grafy).
fn merit_disky(stop: Arc<AtomicBool>, tx: std::sync::mpsc::SyncSender<crate::incidents::StoreMsg>) {
    const KROK: Duration = Duration::from_secs(30);
    let _ = std::thread::Builder::new().name("disky".into()).spawn(move || {
        let _ = win_sys::threading::set_current_thread_below_normal();
        let mut ctecka = win_sys::smart::Ctecka::default();
        while !stop.load(Ordering::SeqCst) {
            let ts = unix_now();
            let disky = ctecka.kolo(ts);
            // Jen čerstvé: disk v klidu nebo ve spánku se teď neměřil.
            let teploty: Vec<_> = disky
                .iter()
                .filter(|d| d.zmereno_ts == Some(ts))
                .filter_map(|d| Some((d.index, d.temp_c?)))
                .collect();
            *DISKY.lock().unwrap_or_else(|e| e.into_inner()) = disky;
            if !teploty.is_empty() {
                let k = store::prehled::Kbelik {
                    ts: ts - ts.rem_euclid(store::prehled::KROK_S),
                    disky: teploty,
                    ..Default::default()
                };
                // Plný kanál = zápis nestíhá; bod chybí, nic se neděje.
                let _ = tx.try_send(crate::incidents::StoreMsg::Prehled(vec![k]));
            }
            wait_or_stop(&stop, KROK);
        }
    });
}

/// První start po aktualizaci: dopočítá ze vzorků procesů, která aplikace
/// za poslední den systém nejvíc zatěžovala. Bez toho by osa v Tasks
/// byla den prázdná, přestože data v historii jsou. Vlákno s nízkou
/// prioritou, po minutových krocích; dál už přehled skládá sampler.
fn doplnit_prehled(
    db_path: &std::path::Path,
    stop: Arc<AtomicBool>,
    live: Arc<RwLock<LiveSample>>,
    tx: std::sync::mpsc::SyncSender<crate::incidents::StoreMsg>,
) {
    let conn = match store::open_readonly(db_path) {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(error = %e, "přehled za minulý den se nedoplní");
            return;
        }
    };
    if !store::prehled::top_prazdny(&conn) {
        return;
    }
    let do_ts = unix_now() - store::prehled::KROK_S;
    let _ = std::thread::Builder::new()
        .name("prehled-doplneni".into())
        .spawn(move || {
            let _ = win_sys::threading::set_current_thread_below_normal();
            // Celková paměť přijde s prvním vzorkem.
            let ram_b = loop {
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                let mb = live.read().expect("live lock poisoned").system.mem_total_mb;
                if mb > 0 {
                    break mb as f64 * 1024.0 * 1024.0;
                }
                wait_or_stop(&stop, Duration::from_millis(500));
            };
            let mut davka = Vec::new();
            let mut posledni = 0;
            let mut celkem = 0;
            for ts in (do_ts - 86_400..do_ts).step_by(60) {
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                if let Ok(Some((ts, radky))) = store::history::procs_at(&conn, ts) {
                    let ts = ts - ts.rem_euclid(store::prehled::KROK_S);
                    let top = crate::prehled::top_z_historie(&radky, ram_b);
                    if ts > posledni && !top.is_empty() {
                        posledni = ts;
                        celkem += 1;
                        davka.push(store::prehled::Kbelik { ts, top, ..Default::default() });
                    }
                }
                if davka.len() >= 120 {
                    let k = std::mem::take(&mut davka);
                    if tx.send(crate::incidents::StoreMsg::Prehled(k)).is_err() {
                        return;
                    }
                }
                std::thread::sleep(Duration::from_millis(3));
            }
            let _ = tx.send(crate::incidents::StoreMsg::Prehled(davka));
            tracing::info!(celkem, "přehled za minulý den doplněn z historie");
        });
}

/// Zapisovací vlákno store: přijímá ticky sampleru, dávkově zapisuje
/// do SQLite a v intervalu pouští retenci. Jediný zapisovatel DB.
fn store_loop(
    mut conn: store::Connection,
    cfg: Arc<RwLock<Config>>,
    stop: Arc<AtomicBool>,
    rx: std::sync::mpsc::Receiver<crate::incidents::StoreMsg>,
    uvolni: Arc<AtomicBool>,
) {
    use std::sync::mpsc::RecvTimeoutError;

    if let Err(e) = win_sys::threading::set_current_thread_below_normal() {
        tracing::warn!(error = %e, "nepodařilo se snížit prioritu zapisovacího vlákna");
    }

    let mut last_retention = Instant::now();
    // Jména procesů se přepisovala každou sekundu, přestože se nemění.
    let mut names = store::samples::NameCache::default();
    let mut davka = Davka { zadost: uvolni, ..Davka::default() };
    loop {
        // Krátký timeout kvůli žádosti o uvolnění zámku (Davka::zadost):
        // audit na zámek čeká jen dvě sekundy.
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(msg) => zpracuj(&mut conn, msg, &mut names, &mut davka),
            Err(RecvTimeoutError::Timeout) => {}
            // Sampler skončil a kanál je prázdný → konec.
            Err(RecvTimeoutError::Disconnected) => break,
        }
        davka.vyrid_zadost(&conn, &mut names);
        // Vzorek nesmí v otevřené transakci čekat donekonečna — když
        // sampler na chvíli ztichne, dávka se dopíše i nedoplněná.
        if davka.zacatek.is_some_and(|z| z.elapsed() >= MAX_CEKANI_DAVKY) {
            davka.commit(&conn, &mut names);
        }

        let interval = {
            let cfg = cfg.read().expect("config lock poisoned");
            store::retention_interval(&cfg)
        };
        if last_retention.elapsed() >= interval {
            last_retention = Instant::now();
            // Retence si otevírá vlastní transakci — dávka musí být
            // zapsaná dřív, jinak by BEGIN uvnitř BEGIN selhal.
            davka.commit(&conn, &mut names);
            if let Err(e) = store::retention::tick(&conn) {
                tracing::error!(error = %e, "retenční krok selhal");
            }
            if store::rollback_if_open(&conn) {
                tracing::warn!("retence nechala otevřenou transakci — vráceno");
            }
        }

        if stop.load(Ordering::SeqCst) {
            // Doprázdnit kanál, ať poslední vzorky nezmizí, pak konec.
            while let Ok(msg) = rx.try_recv() {
                zpracuj(&mut conn, msg, &mut names, &mut davka);
            }
            break;
        }
    }
    davka.commit(&conn, &mut names);
    if store::rollback_if_open(&conn) {
        tracing::warn!("zapisovací spojení zůstalo v transakci — vráceno");
    }
    // Čisté ukončení — příští start pozná, že minule nešlo o pád.
    if let Err(e) = store::meta_set(&conn, "clean_shutdown", "1") {
        tracing::warn!(error = %e, "zápis clean_shutdown selhal");
    }
}

/// Kolik ticků sampleru se zapíše jednou transakcí.
///
/// Commit každou sekundu přepisoval do WAL stránky, které příští sekunda
/// dopíše a přepíše znovu. Běhová kontrola naměřila u služby v klidu
/// ~100 KB/s zápisu (~9 GB/den) při rozpočtu 250 MB/den; na skutečném
/// schématu dělá dávka po 10 tickách 2,5× méně. Cenou je, že při
/// výpadku proudu zmizí nejvýš deset posledních sekund vzorků a historie
/// v UI je o tolik pozadu — živé hodnoty se berou z paměti, ne z DB.
const TICKU_NA_DAVKU: u32 = 10;
/// Nejdéle, co smí vzorek čekat v otevřené transakci.
const MAX_CEKANI_DAVKY: Duration = Duration::from_secs(15);

// Žádost jiného zapisovatele (audit akcí), ať zapisovací vlákno pustí
// zámek databáze — pole Davka::zadost, sdílené s Orchestrator.
//
// Otevřená dávka drží zápisový zámek WAL od prvního vzorku až do
// commitu, tedy skoro celých deset sekund z každých deseti. Audit akcí
// zapisuje vlastním spojením a čeká na zámek nejvýš dvě sekundy — bez
// téhle žádosti většinou nedočkal, akce (ukončení procesu, odinstalace)
// proběhla a v historii zásahů po ní nic nezůstalo. Zapisovací vlákno
// žádost vidí do ~100 ms, dávku zapíše a na chvíli dávkování vypne,
// aby mu ji další vzorek hned zase nevzal.
/// Jak dlouho po žádosti se vzorky zapisují po jednom.
const PAUZA_DAVEK: Duration = Duration::from_secs(3);

/// Otevřená transakce s vzorky, které ještě nejsou zapsané.
#[derive(Default)]
struct Davka {
    zacatek: Option<Instant>,
    ticku: u32,
    /// Do kdy se nedávkuje (po žádosti jiného zapisovatele).
    pauza_do: Option<Instant>,
    /// Žádost jiného zapisovatele o uvolnění zámku. Sdílí ji Orchestrator.
    zadost: Arc<AtomicBool>,
}

impl Davka {
    /// Vyřídí žádost jiného zapisovatele: dopíše dávku a dávkování na
    /// chvíli vypne.
    fn vyrid_zadost(&mut self, conn: &store::Connection, names: &mut store::samples::NameCache) {
        if self.zadost.swap(false, Ordering::SeqCst) {
            self.commit(conn, names);
            self.pauza_do = Some(Instant::now() + PAUZA_DAVEK);
        }
    }

    fn davkuje_se(&self) -> bool {
        self.pauza_do.is_none_or(|t| Instant::now() >= t)
    }
}

impl Davka {
    /// Zapíše otevřenou dávku. Po chybě ji vrátí a zahodí cache jmen —
    /// ta by jinak věřila řádkům, které rollback smazal.
    fn commit(&mut self, conn: &store::Connection, names: &mut store::samples::NameCache) {
        if self.zacatek.take().is_none() {
            return;
        }
        self.ticku = 0;
        if let Err(e) = conn.execute_batch("COMMIT") {
            tracing::error!(error = %e, "zápis dávky vzorků selhal");
            store::rollback_if_open(conn);
            *names = store::samples::NameCache::default();
        }
    }
}

/// Jedna zpráva ze sampleru: vzorky do dávky, všechno ostatní hned.
fn zpracuj(
    conn: &mut store::Connection,
    msg: crate::incidents::StoreMsg,
    names: &mut store::samples::NameCache,
    davka: &mut Davka,
) {
    use crate::incidents::StoreMsg;
    davka.vyrid_zadost(conn, names);
    match msg {
        // Někdo jiný chce zapisovat: vzorek jde samostatně a zámek se
        // drží jen milisekundy.
        StoreMsg::Tick(ts, procs, sys) if !davka.davkuje_se() => {
            if let Err(e) = store::samples::insert_tick(conn, ts, &sys, &procs, names) {
                tracing::error!(error = %e, "zápis vzorku selhal");
                store::rollback_if_open(conn);
                *names = store::samples::NameCache::default();
            }
        }
        // Přehled jde do dávky vzorků — vlastní commit každých deset
        // sekund by jen znovu přepisoval tytéž stránky.
        StoreMsg::Prehled(k) if davka.davkuje_se() => {
            if davka.zacatek.is_none() {
                if let Err(e) = conn.execute_batch("BEGIN") {
                    tracing::error!(error = %e, "nelze začít dávku vzorků");
                    return;
                }
                davka.zacatek = Some(Instant::now());
            }
            if let Err(e) = store::prehled::zapis_in(conn, &k) {
                tracing::error!(error = %e, "zápis přehledu selhal");
                store::rollback_if_open(conn);
                *names = store::samples::NameCache::default();
                davka.zacatek = None;
                davka.ticku = 0;
            }
        }
        StoreMsg::Tick(ts, procs, sys) => {
            if davka.zacatek.is_none() {
                if let Err(e) = conn.execute_batch("BEGIN") {
                    tracing::error!(error = %e, "nelze začít dávku vzorků");
                    return;
                }
                davka.zacatek = Some(Instant::now());
            }
            if let Err(e) = store::samples::insert_tick_in(conn, ts, &sys, &procs, names) {
                // Chyba zápisu nesmí shodit službu (SPEC kap. 22). Vrací
                // se celá dávka: rozepsaný tick by v ní zůstal napůl.
                tracing::error!(error = %e, "zápis vzorku selhal");
                store::rollback_if_open(conn);
                *names = store::samples::NameCache::default();
                davka.zacatek = None;
                davka.ticku = 0;
                return;
            }
            davka.ticku += 1;
            if davka.ticku >= TICKU_NA_DAVKU {
                davka.commit(conn, names);
            }
        }
        // Události, incidenty, inventář… jsou vzácné a důležité: zapíšou
        // se hned ve vlastní transakci. Rozepsaná dávka se dopíše předem,
        // jinak by vnořený BEGIN selhal.
        jina => {
            davka.commit(conn, names);
            if let Err(e) = store_msg(conn, jina, names) {
                tracing::error!(error = %e, "zápis do store selhal");
            }
            if store::rollback_if_open(conn) {
                tracing::warn!("zápis nechal otevřenou transakci — vráceno");
            }
        }
    }
}

/// Zapíše jednu zprávu do store.
fn store_msg(
    conn: &mut store::Connection,
    msg: crate::incidents::StoreMsg,
    names: &mut store::samples::NameCache,
) -> Result<(), store::SqlError> {
    use crate::incidents::StoreMsg;
    match msg {
        StoreMsg::Tick(ts, procs, sys) => store::samples::insert_tick(conn, ts, &sys, &procs, names),
        StoreMsg::Prehled(k) => store::prehled::zapis(conn, &k),
        // Dávku už dopsal zpracuj() — samotná zpráva nic nezapisuje.
        StoreMsg::UvolniZamek => Ok(()),
        StoreMsg::PermUse(entries) => {
            // Jedna transakce na celou dávku — dvě stě samostatných
            // zápisů by zbytečně mlelo diskem.
            let tx = conn.transaction()?;
            // Okamžik pozorování je pro celou dávku stejný — je to čas,
            // kdy jsme registr přečetli. Dostanou ho ale jen živé relace
            // (viz PermUseEntry::seen_ts).
            let now = unix_now();
            for e in &entries {
                if let Err(err) = store::permuse::record(
                    &tx,
                    &e.app,
                    &e.capability,
                    e.start_ts,
                    e.stop_ts,
                    e.seen_ts(now),
                ) {
                    tracing::warn!(app = %e.app, error = %err, "zápis použití oprávnění");
                }
            }
            tx.commit()
        }
        StoreMsg::JmenaDisku(disky) => store::samples::upsert_disk_names(conn, &disky),
        StoreMsg::Inventory(apps) => {
            let n = apps.len();
            let r = store::apps::replace_inventory(conn, &apps, &odhlasene_ucty());
            if r.is_ok() {
                // Razítko až TEĎ, po dopsání — UI podle něj pozná, že
                // „Obnovit" doběhlo a v DB je opravdu nový stav.
                INV_WRITTEN_TS.store(unix_now(), Ordering::SeqCst);
                tracing::info!(apps = n, "inventář aplikací zapsán");
            }
            r
        }
        StoreMsg::PathSize {
            identity_key,
            path,
            size_bytes,
            ts,
        } => store::apps::set_path_size(conn, &identity_key, &path, size_bytes, ts),
        StoreMsg::DeleteIncident(id) => store::events::delete_incident(conn, id),
        StoreMsg::Event {
            ts,
            kind,
            pid,
            detail,
        } => store::events::insert_event(conn, ts, kind, pid, Some(&detail)).map(|_| ()),
        StoreMsg::Incident {
            ts,
            kind,
            identity_key,
            culprit,
            detail,
            etl_path,
            window_from,
            window_to,
        } => store::events::insert_incident(
            conn,
            ts,
            kind,
            identity_key.as_deref(),
            culprit.as_deref(),
            Some(&detail),
            etl_path.as_deref(),
            Some(window_from),
            Some(window_to),
        )
        .map(|_| ()),
    }
}

/// Sken po startu (SPEC 16.2): nový minidump → incident BSOD; nečisté
/// vypnutí s restartem stroje bez dumpu → incident bez dumpu. Dedup
/// přes čas incidentu, aby restart služby nezakládal duplicity.
fn startup_crash_scan(conn: &store::Connection) {
    // Úklid dat ze starší verze: incidenty bez viníka (sub-sekundové
    // workery) už nevznikají — staré záznamy jsou jen šum.
    let _ = conn.execute(
        "DELETE FROM incident WHERE kind = 'app_crash' AND (culprit IS NULL OR culprit = '')",
        [],
    );

    let was_clean = store::meta_get(conn, "clean_shutdown").as_deref() == Some("1");
    let _ = store::meta_set(conn, "clean_shutdown", "0");

    let last_scan: i64 = store::meta_get(conn, "bsod_scan_ts")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut newest = last_scan;
    let mut dump_found = false;
    let mut archived_etl: Option<String> = None;
    for f in collector_crash::scan_minidumps(last_scan) {
        newest = newest.max(f.ts);
        dump_found = true;
        match store::events::incident_exists(conn, "bsod", f.ts, 120) {
            Ok(true) => continue,
            Ok(false) => {}
            Err(e) => {
                tracing::warn!(error = %e, "dedup BSOD selhal");
                continue;
            }
        }
        if archived_etl.is_none() {
            archived_etl = archive_blackbox(f.ts);
        }
        let detail = format!(
            "{{\"bugcheck\":{},\"params\":[{},{},{},{}],\"dump\":\"{}\"}}",
            f.bugcheck,
            f.params[0],
            f.params[1],
            f.params[2],
            f.params[3],
            crate::incidents::json_str(&f.dump_path),
        );
        tracing::warn!(bugcheck = f.bugcheck, human = f.human, "nalezen BSOD");
        if let Err(e) = store::events::insert_incident(
            conn,
            f.ts,
            "bsod",
            None,
            Some(f.human),
            Some(&detail),
            archived_etl.as_deref(),
            Some(f.ts - 300),
            Some(f.ts + 60),
        ) {
            tracing::error!(error = %e, "zápis BSOD incidentu selhal");
        }
    }
    if newest > last_scan {
        let _ = store::meta_set(conn, "bsod_scan_ts", &newest.to_string());
    }

    // Nečisté vypnutí bez dumpu: jen když se stroj skutečně restartoval
    // (boot je novější než poslední zapsaný vzorek) — jinak jde jen
    // o tvrdé ukončení služby, ne pád systému.
    if !was_clean && !dump_found {
        let boot_ts = unix_now() - win_sys::sysinfo::system_uptime_s() as i64;
        let last_sample: i64 = conn
            .query_row("SELECT COALESCE(MAX(ts), 0) FROM system_1s", [], |r| {
                r.get(0)
            })
            .unwrap_or(0);
        if last_sample > 0 && boot_ts > last_sample {
            let exists =
                store::events::incident_exists(conn, "bsod", last_sample, 300).unwrap_or(true);
            if !exists {
                tracing::warn!("nečekané vypnutí bez dumpu (výpadek napájení / tvrdý pád)");
                let etl = archive_blackbox(last_sample);
                let _ = store::events::insert_incident(
                    conn,
                    last_sample,
                    "bsod",
                    None,
                    Some("nečekané vypnutí (výpadek napájení?)"),
                    Some("{\"no_dump\":true}"),
                    etl.as_deref(),
                    Some(last_sample - 300),
                    Some(last_sample),
                );
            }
        }
    }
}

/// Archivuje .etl černé skříňky z minulého běhu (obsahuje okno pádu),
/// než ji nová session přepíše. Vrací cestu k archivu.
fn archive_blackbox(ts: i64) -> Option<String> {
    let dir = store::data_dir().ok()?;
    let src = dir.join("blackbox.etl");
    if !src.exists() {
        return None;
    }
    // Dopsat, co ještě leží v bufferech. Po restartu stroje session
    // neběží (archivuje se dřív, než ji `init` založí — soubor by ho
    // jinak přepsal), takže tam tohle volání většinou nic nezmůže;
    // uplatní se, když skříňka po tvrdém zabití procesu osiřela a žije
    // dál. Chybu proto nehlásíme jako problém, viz flush_blackbox.
    collector_etw::flush_blackbox();
    let dst = dir.join(format!("incident-{ts}.etl"));
    let out = match std::fs::rename(&src, &dst) {
        Ok(()) => Some(dst.to_string_lossy().into_owned()),
        Err(e) => {
            tracing::warn!(error = %e, "archivace černé skříňky selhala");
            None
        }
    };
    prune_incident_etls(&dir);
    out
}

/// Kolik nejnovějších archivů černé skříňky se drží. Každý má 64 MB
/// (velikost bufferu autologgeru) — tři znamenají strop 192 MB.
const KEEP_INCIDENT_ETLS: usize = 3;

/// Smaže staré archivy `incident-*.etl`. Bez tohohle rostla složka
/// dat s každým pádem o 64 MB DONEKONEČNA — data nástroje musí mít
/// strop vždy (SPEC kap. 2.3: rozpočet je podmínka). Záznam incidentu
/// v DB zůstává; detail jen přijde o možnost číst syrové ETW okno.
fn prune_incident_etls(dir: &std::path::Path) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut etls: Vec<std::path::PathBuf> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("incident-") && n.ends_with(".etl"))
        })
        .collect();
    // Časové razítko je v názvu — řazení podle názvu je řazení podle času.
    etls.sort();
    while etls.len() > KEEP_INCIDENT_ETLS {
        let old = etls.remove(0);
        match std::fs::remove_file(&old) {
            Ok(()) => tracing::info!(file = %old.display(), "starý archiv černé skříňky smazán"),
            Err(e) => tracing::warn!(error = %e, "archiv černé skříňky se nepodařilo smazat"),
        }
    }
}

/// Lidský důvod, proč se svazek nepodařilo zindexovat — uživatel má
/// vědět proč, ne jen „nejde".
fn index_error_human(e: &fs_index::Error) -> String {
    let s = e.to_string();
    // Kódy z CreateFileW na svazek: 5 = odepřen přístup (bez elevace),
    // 1 = nepodporováno (ne-NTFS), 32 = uzamčeno jiným procesem.
    if s.contains("code: 5") {
        "přístup odepřen — služba potřebuje práva správce".into()
    } else if s.contains("code: 1") || s.contains("code: 50") {
        "svazek nepodporuje USN žurnál (jen NTFS)".into()
    } else if s.contains("code: 32") {
        "svazek je uzamčený jiným programem".into()
    } else if s.contains("code: 21") {
        "zařízení není připravené (odpojený disk?)".into()
    } else {
        format!("nepodařilo se přečíst MFT ({s})")
    }
}

/// Normalizace názvu pro párování aplikace ↔ zástupce: malá písmena,
/// jen alfanumerické znaky. „Google Chrome" == „google chrome" ==
/// „GoogleChrome"; verze a interpunkce nepřekáží.
fn norm_name(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// Index zástupců ze Start Menu: normalizovaný název → cesta k .lnk.
/// Zástupce je nejspolehlivější vodítko — instalátor ho vytvořil přesně
/// pro tu aplikaci. Ikona se ale MUSÍ vzít z cíle zástupce: .lnk není
/// PE soubor, takže by spadla na generickou shell ikonu (session 0).
fn build_lnk_index() -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    let mut roots: Vec<String> = Vec::new();
    if let Ok(pd) = std::env::var("ProgramData") {
        roots.push(format!(r"{pd}\Microsoft\Windows\Start Menu\Programs"));
    }
    let users = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()) + r"\Users";
    if let Ok(rd) = std::fs::read_dir(&users) {
        for e in rd.flatten() {
            roots.push(format!(
                r"{}\AppData\Roaming\Microsoft\Windows\Start Menu\Programs",
                e.path().to_string_lossy()
            ));
        }
    }
    let mut stack: Vec<(std::path::PathBuf, u8)> =
        roots.into_iter().map(|r| (r.into(), 0u8)).collect();
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                if depth < 3 {
                    stack.push((p, depth + 1));
                }
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
                if let Some(stem) = p.file_stem() {
                    map.entry(norm_name(&stem.to_string_lossy()))
                        .or_insert_with(|| p.to_string_lossy().into_owned());
                }
            }
        }
    }
    map
}

/// Ikona souboru, ale jen z místního disku (viz `je_mistni_cesta`).
fn mistni_ikona(cesta: &str) -> Option<win_sys::icon::IconRgba> {
    win_sys::fspath::je_mistni_cesta(cesta).then(|| win_sys::icon::extract(cesta))?
}

/// Ikona aplikace z inventáře — řetěz zdrojů: DisplayIcon/UninstallString
/// → zástupce ze Start Menu (shell vyřeší cíl) → .exe v instalaci
/// (i o úroveň hlouběji) → PNG logo MSIX balíčku (WIC).
fn inventory_icon(
    app: &collector_inv::AppEntry,
    lnk_index: &std::collections::HashMap<String, String>,
    app_paths: &[(String, String)],
) -> Option<core_types::proc::IconData> {
    if let Some(hint) = app.icon_hint.as_deref() {
        let trimmed = hint.trim().trim_matches('"');
        if !std::path::Path::new(trimmed).is_dir() {
            if let Some(i) = win_sys::icon::extract_spec(hint) {
                return Some(to_icon_data(i));
            }
        }
    }

    // Zástupce ze Start Menu — přesná i částečná shoda normalizovaných
    // jmen („Discord Inc. → Discord"). Ikona se bere z CÍLE zástupce
    // (PE resource), případně z jeho IconLocation.
    let want = norm_name(&app.display_name);
    let lnk = lnk_index.get(&want).cloned().or_else(|| {
        // Částečná shoda: zástupce, jehož jméno je v názvu aplikace
        // (nebo naopak) a je dost dlouhé, aby to nebyla náhoda.
        lnk_index
            .iter()
            .filter(|(k, _)| k.len() >= 4 && (want.starts_with(k.as_str()) || k.starts_with(&want)))
            .max_by_key(|(k, _)| k.len())
            .map(|(_, v)| v.clone())
    });
    if let Some(lnk) = lnk {
        if let Some(target) = win_sys::shortcut::resolve_lnk(&lnk) {
            if let Some(i) = mistni_ikona(&target) {
                return Some(to_icon_data(i));
            }
        }
        if let Some((icon_path, idx)) = win_sys::shortcut::lnk_icon_location(&lnk) {
            let spec = format!("{icon_path},{idx}");
            // Zástupce si píše uživatel, může mířit na síť.
            let mistni = collector_inv::mistni_ikona(&spec);
            if let Some(i) = mistni.then(|| win_sys::icon::extract_spec(&spec)).flatten() {
                return Some(to_icon_data(i));
            }
        }
    }

    // Registrované App Paths — aplikace tam samy hlásí svoje .exe.
    if let Some((_, exe)) = app_paths.iter().find(|(name, _)| {
        let stem = name.trim_end_matches(".exe");
        stem.len() >= 4 && (want.starts_with(stem) || stem.starts_with(&want))
    }) {
        if let Some(i) = win_sys::icon::extract(exe) {
            return Some(to_icon_data(i));
        }
    }
    let mut dirs: Vec<&str> = app
        .paths
        .iter()
        .filter(|p| p.role == "install")
        .map(|p| p.path.as_str())
        .collect();
    if let Some(hint) = app.icon_hint.as_deref() {
        if std::path::Path::new(hint).is_dir() {
            dirs.insert(0, hint);
        }
    }
    for d in &dirs {
        if let Some(i) = icon_from_dir(d, &want) {
            return Some(i);
        }
    }
    // MSIX: PNG logo z assetů balíčku (WIC dekódování).
    if app.kind == "msix" {
        for d in &dirs {
            if let Some(i) = msix_logo(d) {
                return Some(i);
            }
        }
    }
    None
}

/// Najde logo PNG v adresáři MSIX balíčku (Assets\*logo*.png apod.).
fn msix_logo(dir: &str) -> Option<core_types::proc::IconData> {
    let mut candidates: Vec<(u32, std::path::PathBuf)> = Vec::new();
    // Assets bývá i zanořené (Assets\Logos, Images\…), proto průchod
    // do dvou úrovní — jinak balíčky jako XboxCompanion ikonu nemají
    // kde vzít.
    let mut bases: Vec<std::path::PathBuf> = vec![
        format!("{dir}\\Assets").into(),
        dir.into(),
        format!("{dir}\\Images").into(),
    ];
    let mut extra = Vec::new();
    for b in &bases {
        if let Ok(rd) = std::fs::read_dir(b) {
            extra.extend(
                rd.flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .take(6),
            );
        }
    }
    bases.extend(extra);
    for base in bases {
        let Ok(rd) = std::fs::read_dir(&base) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("png")) {
                continue;
            }
            let n = p
                .file_name()
                .map(|x| x.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let score = if n.contains("square44") {
                0
            } else if n.contains("storelogo") {
                1
            } else if n.contains("square150") {
                2
            } else if n.contains("logo") {
                3
            } else if n.contains("icon") || n.contains("applist") || n.contains("tile") {
                4
            } else {
                // Poslední možnost: jakýkoli malý PNG (balíčky bez
                // standardních jmen log).
                let small = std::fs::metadata(&p)
                    .map(|m| m.len() < 120_000)
                    .unwrap_or(false);
                if small {
                    5
                } else {
                    continue;
                }
            };
            candidates.push((score * 1000 + n.len() as u32, p));
        }
    }
    candidates.sort_by_key(|(s, _)| *s);
    for (_, p) in candidates.into_iter().take(4) {
        if let Some(i) = win_sys::wic::decode(&p.to_string_lossy()) {
            return Some(to_icon_data(i));
        }
    }
    None
}

/// První použitelná ikona z .exe v adresáři (nejkratší jméno bývá
/// hlavní binárka — instalátory/updatery mívají dlouhá).
fn icon_from_dir(dir: &str, hint: &str) -> Option<core_types::proc::IconData> {
    let rd = std::fs::read_dir(dir).ok()?;
    let mut exes: Vec<std::path::PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")))
        .collect();
    // Nejdřív .exe, jehož jméno odpovídá aplikaci (Discord.exe pro
    // Discord), pak kratší jména — instalátory a updatery mívají
    // dlouhá („DiscordSetup", „unins000").
    exes.sort_by_key(|p| {
        let stem = norm_name(
            &p.file_stem()
                .map(|n| n.to_string_lossy())
                .unwrap_or_default(),
        );
        let matches = !hint.is_empty()
            && stem.len() >= 3
            && (hint.starts_with(&stem) || stem.starts_with(hint));
        let junk = stem.contains("unins") || stem.contains("setup") || stem.contains("update");
        (!matches, junk, stem.len())
    });
    for exe in exes.into_iter().take(4) {
        if let Some(i) = win_sys::icon::extract(exe.to_str()?) {
            return Some(to_icon_data(i));
        }
    }
    // Hlouběji (bin/, app-1.2.3/, Client/…) — spousta aplikací nemá
    // .exe přímo v kořeni instalace. Do 3 úrovní, se stejným
    // hodnocením jmen; .dll až nakonec (bundly tam nosí ikonu).
    let mut stack: Vec<(std::path::PathBuf, u8)> = vec![(dir.into(), 0)];
    let mut candidates: Vec<(bool, bool, usize, std::path::PathBuf)> = Vec::new();
    let mut dirs_seen = 0usize;
    while let Some((d, depth)) = stack.pop() {
        dirs_seen += 1;
        if dirs_seen > 40 || candidates.len() > 24 {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                if depth < 3 {
                    stack.push((p, depth + 1));
                }
                continue;
            }
            let ext_ico = p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ico"));
            let is_exe = p.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe"));
            if !is_exe && !ext_ico {
                continue;
            }
            let stem = norm_name(
                &p.file_stem()
                    .map(|n| n.to_string_lossy())
                    .unwrap_or_default(),
            );
            let matches = !hint.is_empty()
                && stem.len() >= 3
                && (hint.starts_with(&stem) || stem.starts_with(hint));
            let junk = stem.contains("unins")
                || stem.contains("setup")
                || stem.contains("update")
                || stem.contains("crashpad")
                || stem.contains("vcredist");
            // .ico má přednost před .exe při stejné shodě jména.
            candidates.push((!matches, junk, if ext_ico { 0 } else { stem.len() + 1 }, p));
        }
    }
    candidates.sort_by_key(|c| (c.0, c.1, c.2));
    for (_, _, _, exe) in candidates.into_iter().take(6) {
        if let Some(i) = win_sys::icon::extract(exe.to_str()?) {
            return Some(to_icon_data(i));
        }
    }
    None
}

fn to_icon_data(i: win_sys::icon::IconRgba) -> core_types::proc::IconData {
    core_types::proc::IconData {
        w: i.w,
        h: i.h,
        rgba: i.rgba,
    }
}

/// Převod výsledku skenu inventáře na store tvar (store nesmí záviset
/// na kolektorech — oddělené cesty, SPEC kap. 2).
fn to_scan_app(a: collector_inv::AppEntry) -> store::apps::ScanApp {
    store::apps::ScanApp {
        identity_key: a.identity_key,
        kind: a.kind.to_string(),
        display_name: a.display_name,
        publisher: a.publisher,
        version: a.version,
        install_ts: a.install_ts,
        ucet: a.ucet,
        paths: a
            .paths
            .into_iter()
            .map(|p| store::apps::ScanPath {
                path: p.path,
                role: p.role.to_string(),
                source: p.source.to_string(),
                confidence: p.confidence.to_string(),
            })
            .collect(),
    }
}

/// Velikost databáze vč. WAL (pro dlaždici spotřeby).
fn db_size_bytes(db_path: &std::path::Path) -> u64 {
    let main = std::fs::metadata(db_path).map(|m| m.len()).unwrap_or(0);
    let wal = std::fs::metadata(db_path.with_extension("db-wal"))
        .map(|m| m.len())
        .unwrap_or(0);
    main + wal
}

/// Unix čas v sekundách.
fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Spí po daný interval, ale reaguje na stop do ~50 ms.
fn wait_or_stop(stop: &AtomicBool, total: Duration) {
    const SLICE: Duration = Duration::from_millis(50);
    let deadline = Instant::now() + total;
    while Instant::now() < deadline {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        std::thread::sleep(SLICE.min(deadline.saturating_duration_since(Instant::now())));
    }
}

/// Kde leží log služby — do diagnostiky, ať ho tester nemusí hledat.
fn log_dir_for_health() -> String {
    let data = std::env::var("ProgramData").unwrap_or_else(|_| r"C:\ProgramData".into());
    format!(r"{data}\syswatch\logs\svc.log")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::incidents::StoreMsg;

    fn docasna_db(jmeno: &str) -> (store::Connection, std::path::PathBuf) {
        let p = std::env::temp_dir().join(format!("winsent-test-{jmeno}-{}.db", std::process::id()));
        for s in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{}", p.display(), s));
        }
        (store::open(&p).expect("testovací DB"), p)
    }

    fn pocet_vzorku(conn: &store::Connection) -> i64 {
        conn.query_row("SELECT COUNT(*) FROM system_1s", [], |r| r.get(0)).unwrap()
    }

    /// Dávkování nesmí nic ztratit ani nechat viset: rozepsaná dávka se
    /// dopíše před každou jinou zprávou a plná se zapíše sama.
    #[test]
    fn vzorky_se_zapisuji_po_davkach_a_nic_se_neztrati() {
        let (mut conn, p) = docasna_db("davka");
        let mut names = store::samples::NameCache::default();
        let mut davka = Davka::default();
        let sys = SystemSnapshot::default();
        let n = TICKU_NA_DAVKU as i64;

        for ts in 0..n - 1 {
            zpracuj(&mut conn, StoreMsg::Tick(1000 + ts, Vec::new(), sys.clone()), &mut names, &mut davka);
        }
        // Čtenář (IPC) vidí jen zapsané — dávka ještě není plná.
        let ctenar = store::open_readonly(&p).unwrap();
        assert_eq!(pocet_vzorku(&ctenar), 0);
        assert!(!conn.is_autocommit());

        // Událost dopíše rozepsanou dávku a zapíše se sama.
        zpracuj(
            &mut conn,
            StoreMsg::Event { ts: 2000, kind: "test", pid: None, detail: "{}".into() },
            &mut names,
            &mut davka,
        );
        assert_eq!(pocet_vzorku(&ctenar), n - 1);
        assert!(conn.is_autocommit());
        let udalosti: i64 = ctenar.query_row("SELECT COUNT(*) FROM event", [], |r| r.get(0)).unwrap();
        assert_eq!(udalosti, 1);

        // Plná dávka se zapíše sama, bez další zprávy.
        for ts in 0..n {
            zpracuj(&mut conn, StoreMsg::Tick(3000 + ts, Vec::new(), sys.clone()), &mut names, &mut davka);
        }
        assert_eq!(pocet_vzorku(&ctenar), 2 * n - 1);
        assert!(conn.is_autocommit());

        drop(ctenar);
        drop(conn);
        for s in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{}", p.display(), s));
        }
    }

    /// Žádost auditu o zámek: dávka se hned dopíše a další vzorky jdou
    /// po jednom, takže auditní spojení se dočká.
    #[test]
    fn zadost_o_zamek_dopise_davku_a_vypne_davkovani() {
        let (mut conn, p) = docasna_db("zadost");
        let mut names = store::samples::NameCache::default();
        let mut davka = Davka::default();
        let sys = SystemSnapshot::default();
        for ts in 0..3 {
            zpracuj(&mut conn, StoreMsg::Tick(1000 + ts, Vec::new(), sys.clone()), &mut names, &mut davka);
        }
        assert!(!conn.is_autocommit(), "dávka má být otevřená");

        davka.zadost.store(true, Ordering::SeqCst);
        davka.vyrid_zadost(&conn, &mut names);
        assert!(conn.is_autocommit(), "po žádosti nesmí zůstat zámek");

        // Během pauzy se vzorek zapíše hned a zámek se nedrží.
        zpracuj(&mut conn, StoreMsg::Tick(2000, Vec::new(), sys.clone()), &mut names, &mut davka);
        assert!(conn.is_autocommit());
        let ctenar = store::open_readonly(&p).unwrap();
        assert_eq!(pocet_vzorku(&ctenar), 4);

        // Druhé zapisovací spojení (jako audit) zapíše bez čekání.
        let audit = store::open(&p).unwrap();
        audit.busy_timeout(Duration::from_millis(50)).unwrap();
        audit.execute("INSERT INTO event (ts, kind) VALUES (1, 'audit-test')", []).unwrap();

        drop(audit);
        drop(ctenar);
        drop(conn);
        for s in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{}", p.display(), s));
        }
    }
}

#[cfg(test)]
mod snimek_tests {
    use super::*;

    #[test]
    fn nove_a_zmizele_svazky() {
        assert_eq!(zmena_svazku(&['C', 'D'], &['C', 'E']), (vec!['E'], vec!['D']));
        assert_eq!(zmena_svazku(&['C'], &['C']), (vec![], vec![]));
    }

    #[test]
    fn rozbor_prezije_ulozeni_a_starne() {
        let r = core_types::proc::CleanupReport {
            dups: vec![(5, vec![r"C:\a.zip".into(), r"D:\a.zip".into()])],
            zero_byte: vec![],
            junk: vec![(r"C:\Windows\Temp".into(), 7)],
            finished_ts: 1000,
            big_files: vec![('C', r"C:\x".into(), 9)],
            big_dirs: vec![],
        };
        let mut data = vec![ROZBOR_VERZE];
        data.extend(postcard::to_stdvec(&r).unwrap());
        assert_eq!(rozbal_rozbor(&data), Some(r));
        // Useknutý, prázdný nebo z jiné verze = jako by nebyl.
        assert_eq!(rozbal_rozbor(&data[..data.len() - 3]), None);
        assert_eq!(rozbal_rozbor(&[]), None);
        data[0] += 1;
        assert_eq!(rozbal_rozbor(&data), None);

        assert!(rozbor_plati(1000, 1000) && rozbor_plati(1000, 1000 + ROZBOR_PLATI_S - 1));
        assert!(!rozbor_plati(1000, 1000 + ROZBOR_PLATI_S));
        assert!(!rozbor_plati(1000, 999));
    }

    #[test]
    fn snimek_se_neprepisuje_kvuli_drobnym_zmenam() {
        // Systémový svazek: 2,17 mil. záznamů, mezi stavbami pár tisíc
        // souborů v tempu — to se nepřepisuje (dřív 140 MB pokaždé).
        assert!(!snimek_je_zastaraly(Some(2_170_000), 2_172_500, Some(1800)));
        // Instalace hry: desítky tisíc souborů navíc → přepsat.
        assert!(snimek_je_zastaraly(Some(2_170_000), 2_240_000, Some(1800)));
        // Po 12 hodinách i beze změny.
        assert!(snimek_je_zastaraly(Some(2_170_000), 2_170_000, Some(SNIMEK_MAX_STARI_S)));
        // Žádný použitelný snímek → uložit.
        assert!(snimek_je_zastaraly(None, 10, Some(5)));
        assert!(snimek_je_zastaraly(Some(10), 10, None));
        // Prázdný snímek a nový obsah: dělení nulou nesmí nastat.
        assert!(snimek_je_zastaraly(Some(0), 5, Some(5)));
    }
}
