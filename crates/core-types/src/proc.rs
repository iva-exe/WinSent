//! Typy pro živé procesy a systémové metriky (v1, SPEC kap. 3.1).

use serde::{Deserialize, Serialize};

/// Čas vzniku procesu přes JSON jako řetězec, přes postcard jako číslo.
///
/// FILETIME je počet setin mikrosekundy od roku 1601, dnes zhruba
/// 1,34 × 10¹⁷. JavaScript umí přesně jen celá čísla do 2⁵³ ≈ 9 × 10¹⁵,
/// takže se hodnota v UI zaokrouhlí na násobek šestnácti — naměřeno:
/// 133785551234567891 se vrátilo jako …888. Validační vrstva pak
/// porovnala vrácené číslo s tím, co má systém, neshodla se a ukončení
/// procesu odmítla s hláškou o recyklovaném PID. Nešlo tedy ukončit
/// skoro nic a vypadalo to jako chyba té pojistky.
///
/// Přes IPC (postcard) se pořád posílá i64 — tam žádný problém není
/// a řetězec by jen zvětšoval každý vzorek.
mod filetime_json {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &i64, s: S) -> Result<S::Ok, S::Error> {
        if s.is_human_readable() {
            s.serialize_str(&v.to_string())
        } else {
            s.serialize_i64(*v)
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
        if !d.is_human_readable() {
            return i64::deserialize(d);
        }
        // UI může poslat řetězec i číslo (staré uložené stavy).
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Either {
            Text(String),
            Num(i64),
        }
        match Either::deserialize(d)? {
            Either::Text(s) => s.parse().map_err(serde::de::Error::custom),
            Either::Num(n) => Ok(n),
        }
    }
}

/// Jeden proces v aktuálním snapshotu sampleru.
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProcRow {
    pub pid: u32,
    pub parent_pid: u32,
    /// Čas vzniku procesu — s PID tvoří stabilní identitu instance
    /// (PID se recykluje; každá mutace se validuje proti téhle dvojici).
    /// Do UI jde jako řetězec, viz `filetime_json`.
    #[serde(with = "filetime_json")]
    pub create_time: i64,
    /// Jméno image (bez cesty). Prázdné jméno u pid 0 = System Idle.
    pub name: String,
    /// CPU v % celkové kapacity všech jader (0–100), z delty vzorků.
    pub cpu_pct: f32,
    /// SOUKROMÁ pracovní sada v bajtech — paměť, kterou proces nesdílí
    /// s nikým jiným. Právě tohle číslo ukazuje Správce úloh ve sloupci
    /// „Paměť" a jen tohle jde bezpečně sčítat přes procesy jedné
    /// aplikace; celá pracovní sada by sdílené stránky započítala
    /// u každého procesu znovu.
    pub ws_bytes: u64,
    /// Private bytes (commit) v bajtech.
    pub priv_bytes: u64,
    pub threads: u32,
    pub session_id: u32,
    /// Disk I/O v bajtech za sekundu (čtení + zápis zvlášť), z delty
    /// kumulativních čítačů mezi vzorky.
    pub disk_r_bps: u64,
    pub disk_w_bps: u64,
    /// Využití GPU procesem v % (PDH GPU Engine, součet přes enginy).
    /// Jako Správce úloh; 0 když PDH counter není.
    pub gpu_pct: f32,
    /// Identita aplikace, pod kterou proces patří (v2, SPEC kap. 4).
    pub identity_key: String,
    /// Zobrazované jméno aplikace (např. „Google Chrome“, „Windows“).
    pub app_name: String,
    /// Vydavatel z podpisu/VERSIONINFO, když je znám.
    pub publisher: Option<String>,
    /// Ochranná třída procesu (SPEC kap. 4.3).
    pub protection: Protection,
    /// Jak jistá je identita (SPEC kap. 4.4) — `guess`/`path` se v UI
    /// odliší tečkovaným podtrhem.
    pub confidence: Confidence,
    /// VRAM, kterou proces drží na hlavním GPU, v MB. Z PDH
    /// `\GPU Process Memory(*)\Local Usage` (rezidentní v paměti karty),
    /// ne z „Dedicated Usage" — ten je na Win10 rozbitý (KB4490156).
    /// Sdílené alokace se počítají u každého procesu, který je používá,
    /// takže součet může přesáhnout obsazenou VRAM. None = čítač tu
    /// není. Jen živě, do historie se neukládá.
    pub vram_mb: Option<u32>,
}

/// Ochranná třída procesu (SPEC kap. 4.3) — zatím jen pro zobrazení.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Protection {
    /// Kill = BSOD. Šedě + zámek, bez tlačítka.
    Critical,
    /// PPL — kill nemožný.
    Protected,
    /// SYSTEM/SERVICE — kill za potvrzením.
    System,
    #[default]
    /// Běžný uživatelský proces.
    User,
}

/// Ikona aplikace: syrové RGBA pixely (top-down), UI je vykreslí na
/// canvas → data URL. Přenáší se jen jednou na identity_key (cache v UI).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IconData {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

/// Jistota identity (SPEC kap. 4.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    /// Override, MSIX, OS, uninstall záznam nebo platný podpis.
    #[default]
    Exact,
    /// Jen podle adresáře binárky — nespolehlivé, vizuálně odlišené.
    Guess,
}

/// Doplňkové údaje GPU (NVML) pro detail sekci — jen živý pohled,
/// do historie se neukládá (senzory naostro přijdou ve v3).
///
/// Pole za `clock_mhz` jsou vendor-neutrální (D3DKMT + PDH, stejné
/// zdroje jako Správce úloh) a jen živá — do historie nejdou, při
/// zámku času jsou None. Přidávat se smí JEN NA KONEC: postcard nemá
/// jména polí a vložené pole by posunulo čtení všeho za ním.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct GpuInfo {
    pub temp_c: Option<f32>,
    pub vram_used_mb: Option<u64>,
    pub vram_total_mb: Option<u64>,
    pub power_w: Option<f32>,
    pub clock_mhz: Option<u32>,
    /// Otáčky ventilátoru. Some(0) = karta stojí (zero-fan režim);
    /// None = ovladač ventilátor nehlásí (typicky notebook).
    pub fan_rpm: Option<u32>,
    /// Otáčky v % maxima, které hlásí ovladač.
    pub fan_pct: Option<f32>,
    /// Příkon v % limitu desky — D3DKMT ho dává u každého vendora,
    /// i tam, kde watty nejsou.
    pub power_pct: Option<f32>,
    /// Sdílená (systémová) paměť, kterou GPU právě drží, a její strop
    /// (polovina RAM — stejné číslo ukazuje Správce úloh).
    pub shared_used_mb: Option<u64>,
    pub shared_total_mb: Option<u64>,
    /// Vytížení enginů podle typu v % (nejvytíženější engine toho
    /// typu). None = adaptér engine toho typu nemá.
    pub eng_3d: Option<f32>,
    pub eng_copy: Option<f32>,
    pub eng_video_dec: Option<f32>,
    pub eng_video_enc: Option<f32>,
    pub eng_compute: Option<f32>,
}

/// Systémové metriky z téhož vzorku.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SystemSnapshot {
    /// Celkové CPU v % (0–100).
    pub cpu_pct: f32,
    pub mem_used_mb: u64,
    pub mem_total_mb: u64,
    pub proc_count: u32,
    /// Síť: celkový download/upload v bajtech za sekundu (všechna
    /// fyzická rozhraní kromě loopbacku).
    pub net_rx_bps: u64,
    pub net_tx_bps: u64,
    /// GPU využití v % (NVML). None = nedostupné — nikdy nepředstírat
    /// číslo, které nemáme (SPEC kap. 15.2).
    pub gpu_pct: Option<f32>,
    /// Zátěž jednotlivých logických jader v % (0–100).
    pub cores: Vec<f32>,
    /// Doplňkové GPU údaje (teplota, VRAM…), když je NVML.
    pub gpu: Option<GpuInfo>,
    /// Rychlosti fyzických disků (čtení/zápis B/s).
    pub disks: Vec<DiskRate>,
    /// Takt CPU: aktuální průměr a maximum (MHz).
    pub cpu_clock_mhz: u32,
    pub cpu_clock_max_mhz: u32,
    /// Uptime systému v sekundách.
    pub uptime_s: u64,
    /// Součty přes všechny procesy (parita se Správcem úloh).
    pub threads_total: u32,
    pub handles_total: u32,
    /// Signály pro klasifikaci záseku (SPEC kap. 3.3, v3):
    /// hard faulty/s (PDH Page Reads/sec), max hloubka fronty disků,
    /// průměrná latence disku na operaci (ms), příznak thermal throttle.
    pub hard_flt_rate: f32,
    pub disk_qlen: f32,
    pub disk_lat_ms: f32,
    pub thermal_throttle: bool,
    /// Teplota CPU ve °C, jen přes PawnIO. None = PawnIO není, procesor
    /// nepodporuje, nebo se tenhle vzorek nepovedl přečíst. ACPI z
    /// kaskády `thermal` sem schválně nejde: desktopy tudy hlásí spíš
    /// čipset než jádra a dotaz do WMI každou sekundu by stál víc než
    /// celý zbytek vzorku.
    pub cpu_temp_c: Option<f32>,
}

/// Událost na časové ose (zásek, pád procesu…) — markery v grafu.
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventRow {
    pub id: i64,
    pub ts: i64,
    pub kind: String,
    pub pid: Option<u32>,
    /// JSON s doplňky (exit code, lag_ms, klasifikace…).
    pub detail: Option<String>,
}

/// Aplikace z inventáře (v4, SPEC kap. 5).
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppRow {
    /// Klíč shodný s identitou procesů (`app:…` / `msix:…`) — spojuje
    /// inventář s během i ikonami.
    pub identity_key: String,
    /// desktop | msix | os
    pub kind: String,
    pub display_name: String,
    pub publisher: Option<String>,
    pub version: Option<String>,
    pub install_ts: Option<i64>,
    /// Počet cest v mapě souborů (pro seznam bez načítání map).
    pub path_count: u32,
    /// Instalační adresář v registru je, ale na disku NEEXISTUJE —
    /// zbytek po ručně smazané aplikaci (typicky hry). Odinstalátor
    /// takovou položku často nechá v systému viset.
    pub missing_install: bool,
    /// Odinstalátor, který registr slibuje, na disku není. Doplňuje
    /// ho služba (`validate::uninstall_index`) — bez toho by UI
    /// u hry smazané ze Steamu nabídlo úklid registru, přestože ji
    /// Steam pořád odinstalovat umí.
    pub uninstaller_missing: bool,
    /// `NoRemove=1` v registru — Windows odinstalaci nenabízejí ani
    /// v Nastavení (ESET, doplňky Office). Validace ji odmítne.
    pub no_remove: bool,
    /// Aktualizace jiného programu (ParentKeyName, ReleaseType nebo
    /// „(KB…)" ve jménu). Samostatně se neodinstalovává.
    pub is_update: bool,
    /// Balíček ze Storu, který je součástí Windows (podpis System,
    /// záložně prefix rodiny — `win_sys::msix::is_system_family`).
    pub system_package: bool,
    /// V instalační složce leží binárka bezpečnostního produktu
    /// registrovaného v Security Center (antivir, firewall).
    pub security_product: bool,
}

/// Proces, který drží soubor (v8, SPEC kap. 18.1 — Restart Manager).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HolderRow {
    pub pid: u32,
    pub name: String,
    /// critical | service | window | console | explorer | unknown
    pub kind: String,
    pub service: Option<String>,
}

/// Jedna cesta z mapy souborů aplikace (v4, SPEC 5.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppPathRow {
    /// Souborová cesta, nebo registry větev (role == "registry").
    pub path: String,
    /// install | config | data | cache | logs | registry
    pub role: String,
    /// msi | msix | registry | heuristic
    pub source: String,
    /// exact | high | guess — guess se v UI kreslí tečkovaně.
    pub confidence: String,
    /// Velikost (lazy, on-demand) + kdy byla spočtená.
    pub size_bytes: Option<u64>,
    pub size_ts: Option<i64>,
}

/// Logický svazek (v4, SPEC kap. 11.1).
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VolumeRow {
    pub letter: char,
    pub label: String,
    pub fs: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub fixed: bool,
    /// Fyzický disk pod svazkem (spojení se SMART kartou).
    pub disk_index: Option<u32>,
}

/// Atribut SMART disku ATA (řádek tabulky).
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SmartAtribut {
    pub id: u8,
    /// Předpovědní: pod prahem výrobce čeká selhání, ne jen stáří.
    pub predpoved: bool,
    pub hodnota: u8,
    pub nejhorsi: u8,
    /// None = disk prahy nevydal.
    pub prah: Option<u8>,
    /// Surová hodnota (48 bitů); význam si určuje výrobce.
    pub raw: u64,
}

/// Oddíl na fyzickém disku.
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiskOddil {
    pub zacatek: u64,
    pub delka: u64,
    /// data | EFI | vyhrazený | obnovení | Linux | jiný…
    pub druh: String,
    pub pismeno: Option<char>,
}

/// Fyzický disk a jeho zdraví. Co disk nehlásí, je None nebo prázdné.
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiskHealthRow {
    pub index: u32,
    pub model: String,
    pub temp_c: Option<i32>,
    /// Opotřebení (0 = nový, 100+ = za návrhovou životností).
    pub used_pct: Option<u8>,
    pub spare_pct: Option<u8>,
    pub power_on_hours: Option<u64>,
    /// NVMe critical warning bity (0 = OK).
    pub critical: Option<u8>,

    /// 0 neznámý, 1 v pořádku, 2 pozor, 3 špatný; důvody od nejhoršího.
    pub stav: u8,
    pub duvody: Vec<String>,
    /// Proč údaje chybí; prázdné = nechybí.
    pub bez_smart: String,
    /// Disk zrovna spí (nebudí se) — hodnoty jsou z `zmereno_ts`.
    pub spi: bool,
    pub zmereno_ts: Option<i64>,

    /// NVMe | SATA | USB…
    pub sbernice: String,
    /// Rychlost linky teď a nejvyšší možná („SATA 6 Gb/s", „PCIe 3.0 ×4").
    pub rozhrani: String,
    pub rozhrani_max: String,
    pub seriove: String,
    pub firmware: String,
    /// „ACS-3", „NVMe 1.3".
    pub norma: String,
    pub velikost: u64,
    /// None = disk neprozradil.
    pub ssd: Option<bool>,
    pub otacky: Option<u16>,
    pub vymenny: bool,
    pub funkce: Vec<String>,
    pub gpt: Option<bool>,
    pub oddily: Vec<DiskOddil>,

    pub zapnuti: Option<u64>,
    pub nahla_vypnuti: Option<u64>,
    /// Celkem za život disku, v bajtech.
    pub zapsano: Option<u64>,
    pub precteno: Option<u64>,
    pub prikazu_zapisu: Option<u64>,
    pub prikazu_cteni: Option<u64>,
    pub zaneprazdnen_min: Option<u64>,
    pub chyby_dat: Option<u64>,
    pub zaznamu_chyb: Option<u64>,
    /// Pod kolik procent náhradních bloků disk varuje.
    pub spare_mez: Option<u8>,
    /// Nejvyšší teplota podle výrobce a nejvyšší, kterou disk zažil.
    pub temp_mez: Option<i32>,
    pub temp_nejvyssi: Option<i32>,
    /// Minut nad mezní teplotou.
    pub horko_min: Option<u64>,
    /// Jednotlivá čidla NVMe.
    pub cidla: Vec<i32>,
    /// Tabulka SMART (ATA); u NVMe prázdná, hodnoty nese řádek sám.
    pub atributy: Vec<SmartAtribut>,
}

/// Nález hledání v MFT indexu (v4, SPEC kap. 11.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileHit {
    pub path: String,
    pub name: String,
    /// FILE_ATTRIBUTE_* bity (adresář/skrytý/systémový → barvy v UI).
    pub attrs: u32,
    pub size_bytes: Option<u64>,
}

/// Výsledek úklidové analýzy disků (v4E).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CleanupReport {
    /// (velikost, cesty) — potvrzené duplicity (jméno+velikost+hash).
    pub dups: Vec<(u64, Vec<String>)>,
    pub zero_byte: Vec<String>,
    /// (cesta, velikost) — temp adresáře k úklidu.
    pub junk: Vec<(String, u64)>,
    pub finished_ts: i64,
    /// Největší soubory a složky po svazcích: (písmeno, cesta, velikost).
    pub big_files: Vec<(char, String, u64)>,
    pub big_dirs: Vec<(char, String, u64)>,
}

/// Startup položka (v6, SPEC kap. 7).
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StartupRow {
    /// `{source}|{name}` — klíč pro přepnutí.
    pub id: String,
    pub name: String,
    /// run_user | run_machine | folder_user | folder_common | task |
    /// service | msix | shell
    pub source: String,
    pub command: String,
    /// Nastartuje se položka automaticky? U služby je to typ spuštění
    /// (automaticky × ručně), NE informace o tom, jestli teď běží.
    pub enabled: bool,
    /// Běží služba právě teď? `None` u všeho, co službou není.
    ///
    /// Odděleno od `enabled`, protože „zapnuto" se dá číst obojím
    /// způsobem a čtenář záznamu si to spletl: služba nastavená na
    /// automatický start může být zastavená a naopak ručně spouštěná
    /// služba může běžet.
    pub running: Option<bool>,
    /// Lze přepínat? (Winlogon hooky ne — jen varování.)
    pub toggleable: bool,
    /// Patří položka Windows? Rozhoduje se JEDNOU ve validační vrstvě
    /// (`validate::system_startup_reason`) a verdikt sem jen cestuje —
    /// UI vlastníka souboru z WebView nepřečte a druhé pravidlo v UI by
    /// se s tím prvním nutně rozešlo.
    pub system: bool,
    /// Proč je systémová, česky. Jde rovnou do popisku v UI.
    pub system_reason: Option<String>,
    /// Identita aplikace, která položku vlastní (ikona + seskupení).
    pub identity_key: Option<String>,
    pub app_name: Option<String>,
    pub publisher: Option<String>,
    /// Varování u položky, kterou vypnout JDE, ale něco důležitého s ní
    /// přestane fungovat (doprovodná služba ovladače, Office, aktualizace
    /// WebView2). Česky, jde rovnou do UI; `None` = nic zvláštního.
    /// Počítá ho `validate::startup_caution`.
    pub caution: Option<String>,
}

/// Incident (zásek s viníkem, pád aplikace, BSOD) — SPEC kap. 16.
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IncidentRow {
    pub id: i64,
    pub ts: i64,
    pub kind: String,
    pub identity_key: Option<String>,
    pub culprit: Option<String>,
    pub detail: Option<String>,
    pub window_from: Option<i64>,
    pub window_to: Option<i64>,
}

/// Rychlost jednoho fyzického disku v aktuálním vzorku.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DiskRate {
    pub index: u32,
    pub r_bps: u64,
    pub w_bps: u64,
}

/// Jeden RAM modul (SMBIOS Type 17).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RamModuleInfo {
    pub size_mb: u64,
    /// Co modul umí, v MT/s.
    pub speed_mts: u32,
    /// Na čem modul běží, v MT/s — už přepočtené, i když ho deska
    /// hlásila jako takt (viz `configured_was_clock`).
    pub configured_mts: u32,
    pub slot: String,
    pub manufacturer: String,
    pub part_number: String,
    /// Typ paměti („DDR4"); prázdný, když ho deska nehlásí.
    pub mem_type: String,
    /// Skutečný takt v MHz (u DDR polovina MT/s). 0 = neznámo.
    pub clock_mhz: u32,
    /// Deska do pole rychlosti zapsala takt v MHz místo MT/s (starší
    /// tabulky SMBIOS to tak mají ve specifikaci). Jiné nástroje pak
    /// ukazují poloviční číslo a radí zapnout XMP, které zapnuté je —
    /// proto se to nese až do UI a do záznamu o počítači.
    pub configured_was_clock: bool,
}

/// Popis fyzického disku.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiskDesc {
    pub index: u32,
    pub model: String,
}

/// Statické informace o komponentách — zjišťují se jednou při startu
/// služby (SPEC kap. 15.1), UI si je vyžádá přes QuerySysInfo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct StaticInfo {
    pub cpu_name: String,
    pub cpu_base_mhz: u32,
    pub physical_cores: u32,
    pub logical_cores: u32,
    pub l1_kb: u32,
    pub l2_kb: u32,
    pub l3_kb: u32,
    pub ram_modules: Vec<RamModuleInfo>,
    pub ram_slots: u32,
    pub gpu_name: Option<String>,
    pub disks: Vec<DiskDesc>,
}

/// Jeden bod historie systémových metrik (z tabulky system_1s).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SystemPoint {
    pub ts: i64,
    pub cpu_pct: f32,
    pub mem_used_mb: u64,
    pub net_rx_bps: u64,
    pub net_tx_bps: u64,
    pub gpu_pct: Option<f32>,
}

/// Řádek procesu z historie (tabulky sample_1s + proc_names).
/// Užší než ProcRow — historie nedrží vlákna ani session.
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistProcRow {
    pub pid: u32,
    pub name: String,
    pub cpu_pct: f32,
    pub ws_bytes: u64,
    pub disk_r_bps: u64,
    pub disk_w_bps: u64,
    /// Využití GPU v % v tom okamžiku. `None` u vzorků z doby, kdy se
    /// GPU do historie ještě nezapisovalo.
    pub gpu_pct: Option<f32>,
    /// Identita aplikace (v2) — náhled minulosti seskupuje a ikonuje
    /// stejně jako živý list. Prázdné u vzorků před migrací 5.
    pub identity_key: Option<String>,
    pub app_name: Option<String>,
    pub publisher: Option<String>,
}

/// Bod zátěže jedné aplikace (součet přes její procesy).
#[derive(Default, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AppPoint {
    pub ts: i64,
    pub cpu_pct: f32,
    pub ws_bytes: u64,
    /// None = vzorek z doby, kdy se GPU procesů ještě neukládalo.
    pub gpu_pct: Option<f32>,
    pub disk_r_bps: u64,
    pub disk_w_bps: u64,
}

/// Kolik aplikace za poslední den přenesla.
#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetAppDen {
    pub identity_key: String,
    pub app_name: String,
    pub publisher: Option<String>,
    pub rx: u64,
    pub tx: u64,
    pub last_ts: i64,
}

/// Protějšek aplikace v úseku času: kam a kolik, nikdy co.
#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetCilRow {
    /// Prázdná = součet drobných protějšků nad strop řádků.
    pub adresa: String,
    /// Jméno z reverzního DNS; None = zatím neznáme.
    pub jmeno: Option<String>,
    /// 0 = náhodný port klienta.
    pub port: u16,
    pub rx: u64,
    pub tx: u64,
}

/// Základní deska, firmware a stroj (v9, SPEC kap. 15.1).
/// Prázdný řetězec = deska to nehlásí; nic se nedopočítává.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardInfo {
    pub manufacturer: String,
    pub product: String,
    pub version: String,
    pub bios_vendor: String,
    pub bios_version: String,
    pub bios_date: String,
    pub system_manufacturer: String,
    pub system_product: String,
}

/// Stav baterie (v9, SPEC kap. 15.1). `None` u položek, které zařízení
/// nehlásí — u desktopu chybí celá struktura.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BatteryInfo {
    pub percent: Option<u8>,
    pub ac_online: bool,
    pub charging: bool,
    pub remaining_s: Option<u32>,
    pub design_mwh: Option<u32>,
    pub full_mwh: Option<u32>,
    pub cycles: Option<u32>,
    /// Opotřebení v % (0 = jako nová). None, když chybí kapacity.
    pub wear_pct: Option<f32>,
}

/// Tepelný stav CPU (v9, SPEC kap. 15.2). Teplota je `None`, když ji
/// stroj nehlásí — `temp_source` vždy řekne, čemu uživatel věří.
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CpuThermalInfo {
    pub celsius: Option<f32>,
    /// „PawnIO" | „ACPI" | „nedostupné".
    pub temp_source: String,
    pub clock_mhz: u32,
    pub max_mhz: u32,
    pub throttling: bool,
}

/// Kompletní hardwarový přehled (v9, SPEC kap. 15). Skládá se ze
/// statického inventáře (čte se jednou) a stavu, který se obnovuje.
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HardwareReport {
    pub board: BoardInfo,
    pub battery: Option<BatteryInfo>,
    pub cpu_thermal: CpuThermalInfo,
    /// Zdraví disků — sdílené s v4 (SPEC 11.1), tady u komponenty.
    pub disks: Vec<DiskHealthRow>,
    /// Svazky pro obsazenost u každého disku.
    pub volumes: Vec<VolumeRow>,
    /// Všechna přítomná zařízení — jméno, model, výrobce, ovladač.
    pub devices: Vec<DeviceRow>,
    /// Stránkovací soubor: kolik ho je a kolik se ho používá.
    pub pagefile: Option<PagefileRow>,
    /// Kdy byl přehled sestaven (unix).
    pub ts: i64,
}

/// Stránkovací soubor. Když paměť dojde, tohle je to, co se místo ní
/// používá — a tím pádem i důvod, proč se počítač zdá pomalý.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PagefileRow {
    /// Kde leží (`C:\pagefile.sys`).
    pub path: String,
    pub size_mb: u64,
    pub used_mb: u64,
    /// Nejvyšší naměřené využití od startu systému.
    pub peak_mb: u64,
}

/// Jedno zařízení ze systémového stromu (v9, SPEC kap. 15.1) — tentýž
/// zdroj, ze kterého čte Správce zařízení.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceRow {
    pub name: String,
    pub manufacturer: String,
    /// Technická třída („Display", „Net") a její lidský popis.
    pub class: String,
    pub class_desc: String,
    /// Hardwarové ID — obsahuje VID/PID, tedy skutečný model.
    pub hardware_id: String,
    /// Klíč FYZICKÉHO zařízení. Jedna klávesnice se v systému objeví
    /// jako několik zařízení (rozhraní, HID kolekce) — pod tímhle klíčem
    /// patří k sobě. Podrobnosti v collector-hw::device_group_key.
    pub group_key: String,
    /// Jméno pro celou skupinu — to nejvýstižnější, které se o zařízení
    /// dá zjistit. Všechny řádky jedné skupiny ho mají shodné.
    pub group_name: String,
    pub driver_version: String,
    pub driver_date: String,
    /// 0 = běží v pořádku; jinak kód problému (vykřičník ve Správci).
    pub problem_code: u32,
}

/// Připojená obrazovka a její aktuální režim (v9).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayRow {
    pub adapter: String,
    pub monitor: String,
    pub width: u32,
    pub height: u32,
    pub refresh_hz: u32,
    pub primary: bool,
}

/// Jedno síťové spojení nebo naslouchající port (v9, SPEC kap. 12).
/// Adresy jako text — UI je jen zobrazuje a postcard je tak přenese
/// bez vlastních typů.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnRow {
    /// "tcp" | "udp".
    pub proto: String,
    pub local: String,
    pub local_port: u16,
    /// Prázdné u naslouchajících portů a UDP.
    pub remote: String,
    pub remote_port: u16,
    /// PTR jméno vzdálené adresy, když už ho resolver zná.
    pub remote_name: Option<String>,
    /// TCP stav ("established", "listen"…), u UDP "udp".
    pub state: String,
    pub pid: u32,
}

/// Spojení jedné aplikace (v9) — seskupené podle identity (kap. 4).
#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppNetRow {
    pub identity_key: String,
    pub app_name: String,
    pub publisher: Option<String>,
    /// Kolik procesů aplikace má aspoň jedno spojení.
    pub proc_count: u32,
    /// Aktivní spojení (established) / naslouchající porty.
    pub established: u32,
    pub listening: u32,
    /// Trafik aplikace teď: bajty za sekundu (ETW Kernel-Network).
    pub rx_bps: u64,
    pub tx_bps: u64,
    pub conns: Vec<ConnRow>,
}

/// Síťový adaptér s IP konfigurací (v9, sekce Connection).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetAdapterRow {
    pub name: String,
    pub description: String,
    pub mac: String,
    /// "ethernet" | "wifi" | "virtual" | "other".
    pub kind: String,
    pub up: bool,
    /// Rychlost linky v Mb/s (0 = nehlásí).
    pub link_mbps: u64,
    pub ips: Vec<String>,
    pub gateways: Vec<String>,
    pub dns: Vec<String>,
    pub dhcp: bool,
}

/// WiFi síť viditelná z poslední cache skenování (v9).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WifiNetworkRow {
    pub ssid: String,
    pub signal_pct: u32,
    pub secured: bool,
    pub connected: bool,
}

/// Stav připojení (v9, sekce Connection): adaptéry + WiFi.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionReport {
    pub adapters: Vec<NetAdapterRow>,
    /// Má stroj vůbec WiFi kartu? Bez ní se sekce WiFi nepředstírá.
    pub wifi_present: bool,
    /// Aktuální připojení: (popis karty, SSID, signál %, rx/tx Mb/s).
    pub wifi_connection: Option<WifiNetworkRow>,
    pub wifi_networks: Vec<WifiNetworkRow>,
}

/// Stav ochrany Windows (v9, SPEC kap. 13.1). `None` = nejde zjistit
/// nebo neexistuje (legacy BIOS nemá Secure Boot) — nikdy se nehádá.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProtectionReport {
    /// Antiviry ze Security Center: (jméno, běží, aktuální definice).
    /// (jméno, běží realtime, aktuální definice, osiřelá registrace).
    /// Osiřelá = program, který se registroval, na disku není — Security
    /// Center registraci po odinstalaci nemusí uklidit.
    pub av: Vec<(String, bool, bool, bool)>,
    /// Defender detaily, když je aktivní: (realtime, stáří definic
    /// ve dnech, stáří rychlého skenu ve dnech).
    pub defender: Option<(bool, Option<u32>, Option<u32>)>,
    /// Firewall per profil: doména, privátní, veřejná.
    pub fw_domain: Option<bool>,
    pub fw_private: Option<bool>,
    pub fw_public: Option<bool>,
    pub uac_enabled: bool,
    /// 0 = bez výzvy … 5; 2 je výchozí souhlas na zabezpečené ploše.
    pub uac_admin_prompt: Option<u32>,
    pub secure_boot: Option<bool>,
    /// (zapnutý, verze specifikace).
    pub tpm: Option<(bool, String)>,
    /// BitLocker per svazek: (písmeno, 0 nešifrováno / 1 chráněno / 2 jiné).
    pub encryption: Vec<(String, u32)>,
    /// Verze systému a stav aktualizací (SPEC kap. 13.1).
    pub os: OsInfoRow,
}

/// Verze Windows a stav aktualizací. Samé čtení z registru — žádné
/// hledání aktualizací po síti (to trvá desítky sekund a umí se zaseknout).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OsInfoRow {
    /// „Windows 11 Pro".
    pub product: String,
    /// „24H2" — označení funkční aktualizace.
    pub display_version: Option<String>,
    pub build: u32,
    pub ubr: u32,
    pub arch: String,
    /// Kdy byl systém nainstalován (unix).
    pub install_ts: Option<i64>,
    /// Poslední úspěšné hledání aktualizací (unix).
    pub update_last_search: Option<i64>,
    /// Poslední úspěšná instalace aktualizace (unix). `None` = nezjištěno,
    /// ne „nikdy" — novější sestavení tenhle záznam nevedou.
    pub update_last_install: Option<i64>,
    /// Surový typ spuštění služby wuauserv. Jen 4 = zakázáno o něčem
    /// vypovídá; 3 je od Windows 10 běžný stav (trigger start), ne
    /// „ruční aktualizace“ — viz win_sys::osinfo.
    pub update_service_start: Option<u32>,
    /// Automatické aktualizace vypnuté zásadou.
    pub update_disabled_by_policy: bool,
}

/// Oprávnění jedné aplikace k jedné schopnosti (v9, SPEC kap. 13.4).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionRow {
    /// webcam | microphone | location | …
    pub capability: String,
    /// PackageFamilyName, nebo cesta k .exe u klasických aplikací.
    pub app: String,
    /// Čitelné jméno aplikace (z cesty nebo z PFN).
    pub app_name: String,
    /// Klíč, pod který patří všechny verze téže aplikace. ConsentStore
    /// klíčuje podle cesty, takže aplikace instalovaná do složky s číslem
    /// verze má vlastní záznam za každou verzi, kterou kdy měla —
    /// pod tímhle klíčem se v UI slijí do jednoho řádku.
    pub group_key: String,
    /// Balená aplikace — jen u té Windows Deny tvrdě VYNUTÍ.
    /// UI podle toho barví: zelená jen kde vynucení opravdu je.
    pub enforced: bool,
    pub allow: bool,
    /// Používá schopnost právě teď (živá tečka).
    pub in_use: bool,
    /// Konec posledního použití (unix).
    pub last_used: Option<i64>,
    /// Začátek posledního použití (unix). S koncem dává dobu, po kterou
    /// aplikace kameru nebo mikrofon opravdu držela — „naposledy včera,
    /// 3 h 12 min" je jiná váha informace než holé „naposledy včera".
    pub last_start: Option<i64>,
}


/// Jedno sezení, kdy aplikace držela kameru, mikrofon nebo polohu (v9D).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermUseRow {
    pub start_ts: i64,
    /// `None` = drží ji právě teď.
    pub stop_ts: Option<i64>,
}

/// Hlášení o pádu, které mají Windows uložené — přeložené do řeči,
/// které rozumí člověk (SPEC kap. 16).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashReportRow {
    pub ts: i64,
    /// Co spadlo.
    pub app: String,
    /// Modul, ve kterém to spadlo — viník. Může být táž aplikace.
    pub module: String,
    /// Jedna věta: co se stalo.
    pub summary: String,
    /// Kdo je viník a podrobnosti, na rozklik.
    pub detail: String,
    /// Kolikrát se totéž (aplikace + modul) stalo za posledních 30 dní.
    /// Opakování je silnější informace než jeden pád.
    pub repeats: u32,
    /// Syrový záznam z protokolu Windows — do exportu pro odborníka.
    pub raw: String,
}

/// Jak je na tom sběr vzorků (diagnostika).
///
/// Vzniklo z konkrétního problému: u testera svítilo „služba běží",
/// ale Tasks byly prázdné. Ping totiž odpovídá IPC vlákno, kdežto
/// procesy dodává sampler — a když sampler nic nevyrobí, nemá to kdo
/// říct. Tohle je ta chybějící odpověď.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectorHealth {
    /// Kolik procesů je v posledním vzorku (0 = sampler zatím nic nedal).
    pub proc_count: u32,
    /// Kdy byl poslední povedený vzorek (unix; 0 = ani jeden).
    pub last_sample_ts: i64,
    /// Kolik vteřin běží služba.
    pub uptime_s: u64,
    /// Co ze sběru na tomhle stroji nefunguje: (zdroj, jak to popsal systém).
    /// Prázdné = všechno jede.
    pub degraded: Vec<(String, String)>,
    /// Kde leží log, kdyby to nestačilo.
    pub log_path: String,
}

/// Jeden ovladač tak, jak ho vidí systém (v10, SPEC kap. 6).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriverRow {
    /// Zařízení, kterému ovladač patří — stejné jméno jako v Hardwaru.
    pub device: String,
    /// Klíč skupiny zařízení, sdílený s Hardwarem.
    pub group_key: String,
    pub class: String,
    pub class_desc: String,
    /// Kdo ovladač napsal.
    pub provider: String,
    pub version: String,
    /// Datum ovladače, jak ho hlásí systém (lokální formát).
    pub date: String,
    /// INF soubor, kterým se instaloval.
    pub inf: String,
    /// Doinstalovaný zvenčí (`oem*.inf`), ne z Windows.
    pub third_party: bool,
    /// 0 = běží v pořádku; jinak kód problému.
    pub problem_code: u32,
}

impl DriverRow {
    /// Datum ve tvaru, který jde řadit.
    ///
    /// Systém ho hlásí v místním formátu („6. 12. 2019", „12/6/2019"),
    /// takže se řadit jako text nedá — „6. 12." by skončilo za „12. 1.".
    /// Rok je přitom to jediné, co u stáří ovladače kohokoliv zajímá.
    pub fn date_sortable(&self) -> (u32, u32, u32) {
        let nums: Vec<u32> = self
            .date
            .split(|c: char| !c.is_ascii_digit())
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse().ok())
            .collect();
        match nums.as_slice() {
            // Rok je ten díl, který je větší než 31.
            [a, b, c] => {
                let (y, rest) = if *a > 31 { (*a, [*b, *c]) } else { (*c, [*a, *b]) };
                // Pořadí dne a měsíce se z čísel spolehlivě poznat nedá;
                // pro řazení podle stáří stačí rok a hrubý zbytek.
                (y, rest[0].max(rest[1]), rest[0].min(rest[1]))
            }
            _ => (0, 0, 0),
        }
    }
}

/// Přehled ovladačů (v10).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriversReport {
    pub drivers: Vec<DriverRow>,
    /// Kolik jich doinstaloval někdo zvenčí.
    pub third_party: u32,
    /// Kolik jich systém hlásí jako problémové.
    pub with_problem: u32,
}

/// Jeden účet na tomhle počítači (v9E, SPEC kap. 14).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserRow {
    pub name: String,
    /// Celé jméno, když ho účet má.
    pub full_name: String,
    pub comment: String,
    pub sid: String,
    /// Má práva správce — hlavní otázka celé sekce (ROADMAP v9 DoD).
    pub admin: bool,
    pub disabled: bool,
    pub locked: bool,
    /// Windows u účtu heslo nevyžadují (`UF_PASSWD_NOTREQD`). NENÍ to
    /// totéž co „účet nemá heslo" — u účtů Microsoft bývá příznak
    /// nastavený běžně, takže se z něj nesmí dělat poplach.
    pub password_not_required: bool,
    /// Přihlašuje se účtem Microsoft (e-mailem).
    pub microsoft: bool,
    /// Poslední přihlášení NA TOMHLE počítači (unix; 0 = nikdy).
    /// Windows tenhle údaj mezi stroji nesdílejí.
    pub last_logon: i64,
    pub logons: u32,
}

/// Správce, který není lokálním účtem (doménová skupina, Entra).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForeignAdminRow {
    pub name: String,
    pub sid: String,
    pub kind: String,
}

/// Users sekce (v9E): kdo na tomhle počítači je a kdo je správce.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsersReport {
    pub users: Vec<UserRow>,
    /// Správci mimo lokální účty. Prázdný seznam na domácím stroji je
    /// normální; na firemním by jejich zamlčení byla lež.
    pub foreign_admins: Vec<ForeignAdminRow>,
    /// Jméno skupiny správců v jazyce systému („Správci").
    pub admin_group: String,
    /// Kdo je právě přihlášený (jméno účtu UI procesu).
    pub current_user: String,
}

/// Security sekce (v9): ochrana + oprávnění.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SecurityReport {
    pub protection: ProtectionReport,
    pub permissions: Vec<PermissionRow>,
}
