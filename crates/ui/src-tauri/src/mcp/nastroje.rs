//! Co můstek umí přečíst. Nic z toho počítač nemění.
//!
//! Odpověď se skládá z vyjmenovaných polí, ne z celých struktur služby:
//! nové pole v protokolu se tak ven nedostane samo. Všechno pak projde
//! maskou v `mcp::odpovez`. Seznamy souborů, projekty a jména od majitele
//! se berou, jen když uživatel ochranu vypnul (`Maska::je_otevrena`).

use super::cas;
use super::maska::{self, Maska};
use crate::roura::volej;
use core_types::proc::{ProcRow, SystemPoint};
use ipc::client as sluzba;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

type Vysledek = Result<Value, String>;

pub struct Nastroj {
    pub jmeno: &'static str,
    pub titul: &'static str,
    pub popis: &'static str,
    /// Parametry: (jméno, typ, popis, povolené hodnoty).
    pub parametry: &'static [Parametr],
    pub spust: fn(&Maska, &Arg) -> Vysledek,
}

pub struct Parametr {
    pub jmeno: &'static str,
    pub typ: &'static str,
    pub popis: &'static str,
    pub hodnoty: &'static [&'static str],
    pub povinny: bool,
}

const fn p(jmeno: &'static str, typ: &'static str, popis: &'static str) -> Parametr {
    Parametr { jmeno, typ, popis, hodnoty: &[], povinny: false }
}
const fn vyber(jmeno: &'static str, popis: &'static str, hodnoty: &'static [&'static str]) -> Parametr {
    Parametr { jmeno, typ: "string", popis, hodnoty, povinny: false }
}
const fn nutny(x: Parametr) -> Parametr {
    Parametr { povinny: true, ..x }
}

const OD: Parametr = p("od", "string", "Začátek, místní čas „YYYY-MM-DD HH:MM“.");
const DO: Parametr = p("do", "string", "Konec, stejný tvar. Výchozí teď.");
const LIMIT: Parametr = p("limit", "integer", "Kolik řádků nejvýš.");

pub const NASTROJE: &[Nastroj] = &[
    Nastroj {
        jmeno: "stav",
        titul: "Stav počítače teď",
        popis: "Živé hodnoty: procesor po jádrech, paměť, grafika, disky, síť, teploty, doba běhu a nejnáročnější aplikace. Dobrý začátek.",
        parametry: &[],
        spust: stav,
    },
    Nastroj {
        jmeno: "procesy",
        titul: "Procesy",
        popis: "Běžící procesy se zátěží, teď nebo v zadaném čase v minulosti (až rok zpátky).",
        parametry: &[
            p("kdy", "string", "Čas „YYYY-MM-DD HH:MM[:SS]“; bez něj teď."),
            vyber("seradit", "Výchozí cpu.", &["cpu", "ram", "gpu", "vram", "disk"]),
            p("hledat", "string", "Část jména procesu nebo aplikace."),
            p("po_aplikacich", "boolean", "Sečíst procesy téže aplikace."),
            LIMIT,
        ],
        spust: procesy,
    },
    Nastroj {
        jmeno: "historie",
        titul: "Průběh v čase",
        popis: "Průměr a maximum po úsecích. system (CPU, RAM, GPU, síť) a disky až rok, teploty 7 dní (disků 25 h), jadra poslední hodinu. Výchozí poslední hodina.",
        parametry: &[
            nutny(vyber("co", "Co číst.", &["system", "teploty", "disky", "jadra"])),
            OD,
            DO,
            p("useku", "integer", "Na kolik úseků čas rozdělit, 1–300. Výchozí 60."),
        ],
        spust: historie,
    },
    Nastroj {
        jmeno: "nejnarocnejsi",
        titul: "Kdo nejvíc zatěžoval",
        popis: "Aplikace, které v daném úseku (posledních 24 h) braly nejvíc.",
        parametry: &[nutny(vyber("co", "Čeho.", &["cpu", "ram", "gpu", "disk", "sit"])), OD, DO],
        spust: nejnarocnejsi,
    },
    Nastroj {
        jmeno: "aplikace",
        titul: "Jedna aplikace",
        popis: "Zátěž a přenosy jedné aplikace v čase (úsek nejvýš 24 h, přenosy jen za posledních 24 h) a co o ní ví seznam programů.",
        parametry: &[
            nutny(p("nazev", "string", "Jméno aplikace nebo jeho část.")),
            OD,
            DO,
            p("useku", "integer", "Na kolik úseků čas rozdělit, 1–300. Výchozí 48."),
        ],
        spust: aplikace,
    },
    Nastroj {
        jmeno: "incidenty",
        titul: "Incidenty a pády",
        popis: "Zamrznutí, špičky a pády zachycené Winsentem a hlášení o pádech z Windows.",
        parametry: &[
            OD,
            DO,
            p("hledat", "string", "Část jména programu."),
            p("podrobne", "boolean", "Přidat původní text hlášení Windows."),
            LIMIT,
        ],
        spust: incidenty,
    },
    Nastroj {
        jmeno: "vypis_padu",
        titul: "Výpis paměti k pádu",
        popis: "Co říkají výpisy paměti kolem času pádu: kód, modul, zásobník.",
        parametry: &[
            nutny(p("program", "string", "Jméno .exe z incidentu.")),
            nutny(p("kdy", "string", "Čas pádu „YYYY-MM-DD HH:MM:SS“.")),
        ],
        spust: vypis_padu,
    },
    Nastroj {
        jmeno: "udalosti",
        titul: "Události",
        popis: "Záznam událostí (pády a zaseknutí procesů) v úseku, výchozí 24 h.",
        parametry: &[OD, DO, LIMIT],
        spust: udalosti,
    },
    Nastroj {
        jmeno: "hardware",
        titul: "Hardware",
        popis: "Procesor, paměťové moduly, deska a BIOS, grafika, obrazovky, baterie, disky a jejich zdraví, svazky, stránkovací soubor, zařízení.",
        parametry: &[p("vsechna_zarizeni", "boolean", "Vypsat i zařízení bez problému.")],
        spust: hardware,
    },
    Nastroj {
        jmeno: "ovladace",
        titul: "Ovladače",
        popis: "Ovladače s verzí a datem. Bez parametru jen cizí a problémové.",
        parametry: &[p("vsechny", "boolean", "I ovladače od Microsoftu.")],
        spust: ovladace,
    },
    Nastroj {
        jmeno: "sit",
        titul: "Síť teď",
        popis: "Adaptéry, Wi-Fi a spojení podle aplikací; u spojení adresa, země, jméno serveru a porty. Jména serverů se dohledávají na pozadí: chybějící zkus za chvíli znovu.",
        parametry: &[p("aplikace", "string", "Vypsat jednotlivá spojení téhle aplikace."), LIMIT],
        spust: sit,
    },
    Nastroj {
        jmeno: "sit_historie",
        titul: "Přenosy za 24 hodin",
        popis: "Kolik která aplikace přenesla, do kterých zemí a na které servery (adresa, jméno, port, objem).",
        parametry: &[p("aplikace", "string", "Jen tahle aplikace."), OD, LIMIT],
        spust: sit_historie,
    },
    Nastroj {
        jmeno: "mistni_sit",
        titul: "Zařízení v místní síti",
        popis: "Kdo je v domácí síti: druh, výrobce, model, adresa a služby. Síť se při dotazu prohledá, trvá to kolem 15 vteřin; veřejná síť ne. Nic se na zařízeních nemění.",
        parametry: &[],
        spust: mistni_sit,
    },
    Nastroj {
        jmeno: "programy",
        titul: "Nainstalované programy",
        popis: "Seznam programů: vydavatel, verze, datum instalace, rozbité záznamy.",
        parametry: &[
            p("hledat", "string", "Část jména nebo vydavatele."),
            p("i_systemove", "boolean", "I aktualizace a součásti Windows."),
            LIMIT,
        ],
        spust: programy,
    },
    Nastroj {
        jmeno: "po_spusteni",
        titul: "Po spuštění",
        popis: "Co se spouští se systémem: položky, služby a úlohy.",
        parametry: &[p("i_systemove", "boolean", "I položky Windows."), p("hledat", "string", "Část jména.")],
        spust: po_spusteni,
    },
    Nastroj {
        jmeno: "zabezpeceni",
        titul: "Zabezpečení",
        popis: "Verze Windows a aktualizace, antivirus, firewall, UAC, Secure Boot, TPM, šifrování a kdo má přístup ke kameře, mikrofonu, poloze…",
        parametry: &[],
        spust: zabezpeceni,
    },
    Nastroj {
        jmeno: "ucty",
        titul: "Účty",
        popis: "Účty Windows a jejich práva. Jména jen s vypnutou ochranou.",
        parametry: &[],
        spust: ucty,
    },
    Nastroj {
        jmeno: "uklid",
        titul: "Místo na disku",
        popis: "Poslední analýza úklidu jen v součtech: duplicity, prázdné a dočasné soubory, největší soubory podle typu. S vypnutou ochranou i cesty.",
        parametry: &[],
        spust: uklid,
    },
    Nastroj {
        jmeno: "soubory",
        titul: "Hledání souborů",
        popis: "Najde soubory a složky podle jména na všech discích. Jen když uživatel v Nastavení vypnul ochranu osobních údajů.",
        parametry: &[
            nutny(p("hledat", "string", "Část jména.")),
            p("disk", "string", "Písmeno disku; bez něj všechny."),
            LIMIT,
        ],
        spust: soubory,
    },
    Nastroj {
        jmeno: "zasahy",
        titul: "Zásahy přes Winsent",
        popis: "Co se přes Winsent mazalo, ukončovalo, vypínalo a odinstalovalo a jak to dopadlo.",
        parametry: &[LIMIT],
        spust: zasahy,
    },
    Nastroj {
        jmeno: "vyvoj",
        titul: "Vývojářské nástroje",
        popis: "Jazyky, správci balíčků, globální balíčky, systémové knihovny (VC++, .NET, DirectX), historie akcí. Projekty jen s vypnutou ochranou. Může trvat i desítky sekund.",
        parametry: &[
            nutny(vyber("co", "Která část.", &["nastroje", "balicky", "knihovny", "historie", "projekty"])),
            p("projekt", "string", "K projektům: jméno jednoho, vypíše jeho repozitář."),
        ],
        spust: vyvoj,
    },
    Nastroj {
        jmeno: "winsent",
        titul: "Winsent samotný",
        popis: "Verze, zdraví sběračů, vlastní spotřeba, velikost databáze, čidla.",
        parametry: &[],
        spust: winsent,
    },
];

// ─────────────────────────────── parametry ───────────────────────────────

pub struct Arg(pub Map<String, Value>);

impl Arg {
    fn text(&self, k: &str) -> Option<&str> {
        self.0.get(k)?.as_str().map(str::trim).filter(|s| !s.is_empty())
    }
    fn ano(&self, k: &str) -> bool {
        match self.0.get(k) {
            Some(Value::Bool(b)) => *b,
            Some(Value::String(s)) => s == "true",
            _ => false,
        }
    }
    fn cislo(&self, k: &str, vychozi: usize, max: usize) -> usize {
        let n = match self.0.get(k) {
            Some(Value::String(s)) => s.trim().parse().ok(),
            Some(v) => v.as_f64().map(|f| f as usize),
            None => None,
        };
        n.unwrap_or(vychozi).clamp(1, max)
    }
    fn cas(&self, k: &str) -> Result<Option<i64>, String> {
        let Some(s) = self.text(k) else { return Ok(None) };
        cas::precti(s)
            .map(Some)
            .ok_or_else(|| format!("„{k}“ musí být místní čas ve tvaru YYYY-MM-DD HH:MM"))
    }
    /// Úsek od–do. `vychozi` a `max` v sekundách.
    fn usek(&self, vychozi: i64, max: i64) -> Result<(i64, i64), String> {
        let ted = cas::ted();
        let k = self.cas("do")?.unwrap_or(ted).min(ted);
        let od = self.cas("od")?.unwrap_or(k - vychozi);
        if od >= k {
            return Err("začátek úseku musí být před koncem a v minulosti".into());
        }
        if k - od > max {
            let (h, d) = (max / 3600, max / 86400);
            let nejvic = if d > 1 { format!("{d} dní") } else { format!("{h} h") };
            return Err(format!("úsek je moc dlouhý, tady jde nejvýš {nejvic}"));
        }
        Ok((od, k))
    }
}

// ─────────────────────────────── tvar odpovědi ───────────────────────────────

/// Tabulka: jména sloupců jednou, pak jen řádky. Pojmenovaná pole
/// u každého řádku by odpověď ztrojnásobila.
fn tabulka(sloupce: &[&str], radky: Vec<Value>) -> Value {
    json!({ "sloupce": sloupce, "radky": radky })
}

/// Prvních `limit` řádků a kolik jich bylo celkem.
fn omez(sloupce: &[&str], mut radky: Vec<Value>, limit: usize) -> Value {
    let celkem = radky.len();
    radky.truncate(limit);
    let mut t = tabulka(sloupce, radky);
    if celkem > limit {
        t["celkem"] = json!(celkem);
    }
    t
}

fn z1(v: impl Into<f64>) -> Value {
    json!((v.into() * 10.0).round() / 10.0)
}
fn z1o(v: Option<impl Into<f64>>) -> Value {
    v.map_or(Value::Null, z1)
}
fn mb(b: u64) -> Value {
    z1(b as f64 / 1_048_576.0)
}
fn gb(b: u64) -> Value {
    z1(b as f64 / 1_073_741_824.0)
}
fn kbs(b: u64) -> Value {
    z1(b as f64 / 1024.0)
}
fn kdy(ts: Option<i64>) -> Value {
    match ts.map(cas::text) {
        Some(s) if !s.is_empty() => json!(s),
        _ => Value::Null,
    }
}
fn ver(s: &str) -> Value {
    json!(maska::verze(s))
}
fn vero(s: &Option<String>) -> Value {
    s.as_deref().map_or(Value::Null, ver)
}
fn chyba(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Část odpovědi, která se nemusí povést: zbytek kvůli ní nepadá.
fn nebo<T>(r: Result<T, ipc::Error>, chyby: &mut Vec<String>, co: &str) -> Option<T> {
    r.map_err(|e| chyby.push(format!("{co}: {e}"))).ok()
}

fn obsahuje(kde: &str, co: &str) -> bool {
    kde.to_lowercase().contains(&co.to_lowercase())
}

/// Hledá se i v zamaskované podobě — jinou druhá strana nezná.
fn sedi(m: &Maska, jmena: &[&str], hledat: Option<&str>) -> bool {
    hledat.is_none_or(|h| jmena.iter().any(|j| obsahuje(&m.text(j), h)))
}

// ─────────────────────────────── jména aplikací ───────────────────────────────

const VLASTNI: &str = "(program ve vlastní složce)";

/// Nepodepsaný program bez instalace služba pojmenuje po složce, ve které
/// leží. Mimo programové složky ji pojmenoval člověk („Rozvod Svoboda“),
/// a tak ji zastoupí jméno .exe, když je známé.
fn jmeno_app(m: &Maska, klic: &str, jmeno: &str, exe: Option<&str>) -> String {
    match klic.strip_prefix("path:") {
        Some(c) if !m.je_otevrena() && !maska::verejna_slozka(c) => exe.unwrap_or(VLASTNI).to_string(),
        _ => jmeno.to_string(),
    }
}

fn bezici(m: &Maska) -> Result<Vec<ProcRow>, ipc::Error> {
    let mut r = volej(sluzba::query_procs)?;
    for p in &mut r {
        p.app_name = jmeno_app(m, &p.identity_key, &p.app_name, Some(&p.name));
    }
    Ok(r)
}

/// Identita → jméno .exe, pro výpisy, které samy proces nenesou.
fn exe_jmena(m: &Maska) -> HashMap<String, String> {
    bezici(m).unwrap_or_default().into_iter().map(|p| (p.identity_key, p.name)).collect()
}

/// Jména aplikací, která jsou jistě jména programů. Detail incidentu
/// nese jen jméno bez identity, takže se nedá posoudit jinak.
/// None = ochrana je vypnutá a neposuzuje se nic.
fn znama_jmena(m: &Maska) -> Option<HashSet<String>> {
    if m.je_otevrena() {
        return None;
    }
    let mut z: HashSet<String> = bezici(m).unwrap_or_default().into_iter().map(|p| p.app_name).collect();
    for x in volej(sluzba::query_apps).unwrap_or_default() {
        z.insert(jmeno_app(m, &x.identity_key, &x.display_name, None));
    }
    for x in volej(|| sluzba::query_net_apps(cas::ted() - DEN)).unwrap_or_default() {
        z.insert(jmeno_app(m, &x.identity_key, &x.app_name, None));
    }
    Some(z)
}

// ─────────────────────────────── stav a procesy ───────────────────────────────

fn stav(m: &Maska, _: &Arg) -> Vysledek {
    let s = volej(sluzba::query_system).map_err(chyba)?;
    let mut chyby = Vec::new();
    let procesy = nebo(bezici(m), &mut chyby, "procesy").unwrap_or_default();
    let hw = nebo(volej(sluzba::query_volumes), &mut chyby, "disky");
    let top = |f: fn(&ProcRow) -> f64| {
        let mut v = po_aplikacich(&procesy);
        v.sort_by(|a, b| f(b).total_cmp(&f(a)));
        v.iter().filter(|p| f(p) > 0.0).take(6).map(|p| (p.app_name.clone(), f(p))).collect::<Vec<_>>()
    };
    Ok(json!({
        "cas": cas::text(cas::ted()),
        "bezi_hodin": z1(s.uptime_s as f64 / 3600.0),
        "procesor": {
            "zatez_pct": z1(s.cpu_pct),
            "jadra_pct": s.cores.iter().map(|c| c.round() as i64).collect::<Vec<_>>(),
            "takt_mhz": s.cpu_clock_mhz,
            "takt_max_mhz": s.cpu_clock_max_mhz,
            "teplota_c": z1o(s.cpu_temp_c),
            "zpomaluje_kvuli_teplote": s.thermal_throttle,
        },
        "pamet": {
            "pouzito_mb": s.mem_used_mb,
            "celkem_mb": s.mem_total_mb,
            "tvrde_vypadky_stranek_za_s": z1(s.hard_flt_rate),
        },
        "grafika": s.gpu.as_ref().map(|g| json!({
            "zatez_pct": z1o(s.gpu_pct),
            "teplota_c": z1o(g.temp_c),
            "vram_pouzito_mb": g.vram_used_mb,
            "vram_celkem_mb": g.vram_total_mb,
            "sdilena_pouzito_mb": g.shared_used_mb,
            "prikon_w": z1o(g.power_w),
            "prikon_pct": z1o(g.power_pct),
            "takt_mhz": g.clock_mhz,
            "ventilator_ot": g.fan_rpm,
            "ventilator_pct": z1o(g.fan_pct),
            "3d_pct": z1o(g.eng_3d),
            "vypocty_pct": z1o(g.eng_compute),
            "dekodovani_videa_pct": z1o(g.eng_video_dec),
            "kodovani_videa_pct": z1o(g.eng_video_enc),
        })),
        "disky": {
            "fronta": z1(s.disk_qlen),
            "odezva_ms": z1(s.disk_lat_ms),
            "provoz": tabulka(&["disk", "cteni_kBs", "zapis_kBs", "teplota_c"], s.disks.iter().map(|d| {
                let t = hw.as_ref().and_then(|(_, z)| z.iter().find(|z| z.index == d.index)).and_then(|z| z.temp_c);
                json!([d.index, kbs(d.r_bps), kbs(d.w_bps), t])
            }).collect()),
        },
        "sit": { "prijem_kBs": kbs(s.net_rx_bps), "odesilani_kBs": kbs(s.net_tx_bps) },
        "pocty": { "procesu": s.proc_count, "vlaken": s.threads_total, "handlu": s.handles_total },
        "nejvic_procesor_pct": top(|p| f64::from(p.cpu_pct)).into_iter().map(|(a, v)| json!([a, z1(v)])).collect::<Vec<_>>(),
        "nejvic_pamet_mb": top(|p| p.ws_bytes as f64).into_iter().map(|(a, v)| json!([a, mb(v as u64)])).collect::<Vec<_>>(),
        "nejvic_grafika_pct": top(|p| f64::from(p.gpu_pct)).into_iter().map(|(a, v)| json!([a, z1(v)])).collect::<Vec<_>>(),
        "nejvic_disk_kBs": top(|p| (p.disk_r_bps + p.disk_w_bps) as f64).into_iter().map(|(a, v)| json!([a, kbs(v as u64)])).collect::<Vec<_>>(),
        "neprecteno": chyby,
    }))
}

/// Procesy sečtené po aplikacích; `pid` je pak počet procesů.
fn po_aplikacich(procesy: &[ProcRow]) -> Vec<ProcRow> {
    let mut m: HashMap<&str, ProcRow> = HashMap::new();
    for p in procesy {
        match m.get_mut(p.identity_key.as_str()) {
            None => {
                let mut n = p.clone();
                n.pid = 1;
                m.insert(&p.identity_key, n);
            }
            Some(s) => {
                s.pid += 1;
                s.cpu_pct += p.cpu_pct;
                s.gpu_pct += p.gpu_pct;
                s.ws_bytes += p.ws_bytes;
                s.priv_bytes += p.priv_bytes;
                s.threads += p.threads;
                s.disk_r_bps += p.disk_r_bps;
                s.disk_w_bps += p.disk_w_bps;
                if let Some(v) = p.vram_mb {
                    s.vram_mb = Some(s.vram_mb.unwrap_or(0) + v);
                }
            }
        }
    }
    m.into_values().collect()
}

fn procesy(m: &Maska, a: &Arg) -> Vysledek {
    let (cas_vzorku, mut radky) = match a.cas("kdy")? {
        None => (cas::ted(), bezici(m).map_err(chyba)?),
        Some(ts) => {
            let (ts, r) = volej(|| sluzba::query_procs_at(ts)).map_err(chyba)?;
            let r = r
                .into_iter()
                .map(|h| ProcRow {
                    pid: h.pid,
                    app_name: jmeno_app(
                        m,
                        h.identity_key.as_deref().unwrap_or(""),
                        h.app_name.as_deref().unwrap_or(&h.name),
                        Some(&h.name),
                    ),
                    identity_key: h.identity_key.unwrap_or_else(|| h.name.clone()),
                    name: h.name,
                    cpu_pct: h.cpu_pct,
                    ws_bytes: h.ws_bytes,
                    disk_r_bps: h.disk_r_bps,
                    disk_w_bps: h.disk_w_bps,
                    gpu_pct: h.gpu_pct.unwrap_or(0.0),
                    publisher: h.publisher,
                    ..Default::default()
                })
                .collect();
            (ts, r)
        }
    };
    let po = a.ano("po_aplikacich");
    // V historii se rodič, vlákna ani VRAM neukládají: nula by lhala.
    let ted = a.text("kdy").is_none();
    radky.retain(|p| sedi(m, &[&p.name, &p.app_name], a.text("hledat")));
    if po {
        radky = po_aplikacich(&radky);
    }
    let klic: fn(&ProcRow) -> f64 = match a.text("seradit").unwrap_or("cpu") {
        "ram" => |p| p.ws_bytes as f64,
        "gpu" => |p| f64::from(p.gpu_pct),
        "vram" => |p| f64::from(p.vram_mb.unwrap_or(0)),
        "disk" => |p| (p.disk_r_bps + p.disk_w_bps) as f64,
        _ => |p| f64::from(p.cpu_pct),
    };
    radky.sort_by(|x, y| klic(y).total_cmp(&klic(x)));
    let zatez = |p: &ProcRow| {
        vec![
            z1(p.cpu_pct),
            mb(p.ws_bytes),
            z1(p.gpu_pct),
            json!(p.vram_mb),
            kbs(p.disk_r_bps),
            kbs(p.disk_w_bps),
        ]
    };
    const Z: [&str; 6] = ["cpu_pct", "ram_mb", "gpu_pct", "vram_mb", "cteni_kBs", "zapis_kBs"];
    let tab = if po {
        let sl = [&["aplikace", "vydavatel", "procesu"][..], &Z[..]].concat();
        omez(&sl, radky.iter().map(|p| {
            let mut r = vec![json!(p.app_name), json!(p.publisher), json!(p.pid)];
            r.extend(zatez(p));
            Value::Array(r)
        }).collect(), a.cislo("limit", 40, 500))
    } else {
        let sl = [&["pid", "rodic", "proces", "aplikace", "vydavatel", "vlaken"][..], &Z[..]].concat();
        omez(&sl, radky.iter().map(|p| {
            let mut r = vec![json!(p.pid), json!(ted.then_some(p.parent_pid)), json!(p.name), json!(p.app_name), json!(p.publisher), json!(ted.then_some(p.threads))];
            r.extend(zatez(p));
            Value::Array(r)
        }).collect(), a.cislo("limit", 40, 500))
    };
    Ok(json!({ "cas": cas::text(cas_vzorku), "procesy": tab }))
}

// ─────────────────────────────── historie ───────────────────────────────

/// Průměr a špička po úsecích, bez držení všech vzorků v paměti: rok po
/// minutách je půl milionu bodů.
struct Useky {
    od: i64,
    krok: i64,
    useku: i64,
    /// Úsek → pro každou veličinu (vážený součet, váha, maximum).
    data: BTreeMap<i64, Vec<(f64, f64, f64)>>,
    /// Čas předchozího bodu každé veličiny (chodí seřazené).
    minule: Vec<i64>,
    velicin: usize,
}

/// Kolik sekund zastupuje bod starý tolik sekund: hodinu se drží vzorky
/// po 1 s, týden průměry po 10 s, pak po minutě. Bez váhy by v úseku přes
/// hranici měla poslední hodina desetkrát větší slovo.
fn vaha(stari: i64) -> f64 {
    match stari {
        ..=3609 => 1.0,
        3610..=604_859 => 10.0,
        _ => 60.0,
    }
}

impl Useky {
    fn novy(od: i64, k: i64, useku: usize, velicin: usize) -> Self {
        let krok = ((k - od) as f64 / useku as f64).ceil().max(1.0) as i64;
        Useky { od, krok, useku: useku as i64, data: BTreeMap::new(), minule: vec![i64::MIN; velicin], velicin }
    }
    /// Do kterého úseku čas patří. Bod na samém kraji (služba zaokrouhluje
    /// na desítky sekund) připadne krajnímu, ne vlastnímu.
    fn usek(&self, ts: i64) -> i64 {
        (ts - self.od).div_euclid(self.krok).clamp(0, self.useku - 1)
    }
    fn pridej(&mut self, ts: i64, i: usize, v: Option<f64>, vaha: f64) {
        let Some(v) = v.filter(|v| v.is_finite()) else { return };
        let u = self.usek(ts);
        // Vzorky po sekundě přežijí svou hodinu až o minutu (než přijde
        // úklid); podle stáří by vážily desetkrát, podle rozestupu ne.
        let vaha = vaha.min(ts.saturating_sub(self.minule[i]).max(1) as f64);
        self.minule[i] = ts;
        let r = self.data.entry(u).or_insert_with(|| vec![(0.0, 0.0, f64::MIN); self.velicin]);
        r[i].0 += v * vaha;
        r[i].1 += vaha;
        r[i].2 = r[i].2.max(v);
    }
    fn tabulka(self, jmena: &[String]) -> Value {
        let mut sl = vec!["cas".to_string()];
        for j in jmena {
            sl.push(format!("{j}_prumer"));
            sl.push(format!("{j}_max"));
        }
        let (od, krok) = (self.od, self.krok);
        let radky: Vec<Value> = self
            .data
            .into_iter()
            .map(|(u, r)| {
                let mut x = vec![json!(cas::text(od + u * krok))];
                for (s, n, max) in r {
                    if n == 0.0 {
                        x.extend([Value::Null, Value::Null]);
                    } else {
                        x.extend([z1(s / n), z1(max)]);
                    }
                }
                Value::Array(x)
            })
            .collect();
        let mut t = json!({ "usek_s": krok, "sloupce": sl, "radky": radky });
        if cas::ted() - od > 3600 {
            t["poznamka"] = json!("Starší hodnoty jsou průměry po 10 s (nad 7 dní po minutě), takže max nemusí ukázat krátkou špičku.");
        }
        t
    }
}

/// Dlouhý úsek po kouscích, ať se odpověď služby vejde do rámce pipe.
fn po_kouscich(od: i64, k: i64, dni: i64, mut f: impl FnMut(i64, i64) -> Result<(), ipc::Error>) -> Result<(), String> {
    let mut a = od;
    while a <= k {
        let b = (a + dni * 86400 - 1).min(k);
        f(a, b).map_err(chyba)?;
        a = b + 1;
    }
    Ok(())
}

const DEN: i64 = 86400;

fn historie(_: &Maska, a: &Arg) -> Vysledek {
    let useku = a.cislo("useku", 60, 300);
    let jmena = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    match a.text("co") {
        Some("system") => {
            let (od, k) = a.usek(3600, 366 * DEN)?;
            let mut u = Useky::novy(od, k, useku, 5);
            let ted = cas::ted();
            po_kouscich(od, k, 20, |x, y| {
                for p in volej(|| sluzba::query_system_history(x, y))? {
                    let SystemPoint { ts, .. } = p;
                    u.pridej(ts, 0, Some(p.cpu_pct.into()), vaha(ted - ts));
                    u.pridej(ts, 1, Some(p.mem_used_mb as f64), vaha(ted - ts));
                    u.pridej(ts, 2, p.gpu_pct.map(f64::from), vaha(ted - ts));
                    u.pridej(ts, 3, Some(p.net_rx_bps as f64 / 1024.0), vaha(ted - ts));
                    u.pridej(ts, 4, Some(p.net_tx_bps as f64 / 1024.0), vaha(ted - ts));
                }
                Ok(())
            })?;
            Ok(u.tabulka(&jmena(&["cpu_pct", "ram_mb", "gpu_pct", "prijem_kBs", "odesilani_kBs"])))
        }
        Some("teploty") => {
            let (od, k) = a.usek(3600, 8 * DEN)?;
            let mut body: Vec<(String, Vec<(i64, f32)>)> = Vec::new();
            let mut pridej = |j: String, b: Vec<(i64, f32)>| {
                match body.iter_mut().find(|(x, _)| *x == j) {
                    Some((_, v)) => v.extend(b),
                    None if !b.is_empty() => body.push((j, b)),
                    None => {}
                }
            };
            po_kouscich(od, k, 4, |x, y| {
                let (cpu, gpu, disky) = volej(|| sluzba::query_teploty(x, y))?;
                pridej("procesor_c".into(), cpu);
                pridej("grafika_c".into(), gpu);
                for (i, b) in disky {
                    pridej(format!("disk{i}_c"), b);
                }
                Ok(())
            })?;
            let mut u = Useky::novy(od, k, useku, body.len());
            for (i, (_, b)) in body.iter().enumerate() {
                for (ts, c) in b {
                    u.pridej(*ts, i, Some((*c).into()), 1.0);
                }
            }
            Ok(u.tabulka(&body.iter().map(|(j, _)| j.clone()).collect::<Vec<_>>()))
        }
        Some("disky") => {
            let (od, k) = a.usek(3600, 366 * DEN)?;
            let mut body = Vec::new();
            po_kouscich(od, k, 5, |x, y| {
                body.extend(volej(|| sluzba::query_disk_history(x, y))?);
                Ok(())
            })?;
            let disky: Vec<u32> = body.iter().map(|b| b.1).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
            let mut u = Useky::novy(od, k, useku, disky.len() * 2);
            let ted = cas::ted();
            for (ts, d, r, w) in body {
                let i = disky.iter().position(|x| *x == d).unwrap_or(0) * 2;
                u.pridej(ts, i, Some(r as f64 / 1024.0), vaha(ted - ts));
                u.pridej(ts, i + 1, Some(w as f64 / 1024.0), vaha(ted - ts));
            }
            let j: Vec<String> = disky.iter().flat_map(|d| [format!("disk{d}_cteni_kBs"), format!("disk{d}_zapis_kBs")]).collect();
            Ok(u.tabulka(&j))
        }
        Some("jadra") => {
            let (od, k) = a.usek(3600, 3660)?;
            // Jádro na sloupec, jen průměr: špička po jádrech by tabulku
            // zdvojnásobila a poznat z ní nejde nic, co nepozná průměr.
            let mut u: BTreeMap<i64, BTreeMap<u32, (f64, u32)>> = BTreeMap::new();
            let krok = ((k - od) as f64 / useku as f64).ceil().max(1.0) as i64;
            po_kouscich(od, k, 1, |x, y| {
                for (ts, jadro, pct) in volej(|| sluzba::query_core_history(x, y))? {
                    let r = u.entry((ts - od).div_euclid(krok).clamp(0, useku as i64 - 1)).or_default().entry(jadro).or_default();
                    r.0 += f64::from(pct);
                    r.1 += 1;
                }
                Ok(())
            })?;
            Ok(json!({
                "usek_s": krok,
                "sloupce": ["cas", "prumer_pct_po_jadrech"],
                "radky": u.into_iter().map(|(i, r)| json!([
                    cas::text(od + i * krok),
                    r.values().map(|(s, n)| (s / f64::from(*n)).round() as i64).collect::<Vec<_>>()
                ])).collect::<Vec<_>>(),
            }))
        }
        _ => Err("„co“ musí být system, teploty, disky nebo jadra".into()),
    }
}

fn nejnarocnejsi(mk: &Maska, a: &Arg) -> Vysledek {
    let (druh, bajty) = match a.text("co") {
        Some("cpu") => (1, false),
        Some("ram") => (2, false),
        Some("gpu") => (3, false),
        Some("disk") => (4, true),
        Some("sit") => (5, true),
        _ => return Err("„co“ musí být cpu, ram, gpu, disk nebo sit".into()),
    };
    let (od, k) = a.usek(DEN, DEN + 3600)?;
    let (apps, body) = volej(|| sluzba::query_top_history(druh, od, k)).map_err(chyba)?;
    let mut m: HashMap<u32, (u32, f64, f64, i64)> = HashMap::new();
    for (ts, i, v) in &body {
        let u = m.entry(*i).or_insert((0, 0.0, 0.0, 0));
        let v = f64::from(*v);
        u.0 += 1;
        u.1 += v;
        if v >= u.2 {
            u.2 = v;
            u.3 = *ts;
        }
    }
    let mut v: Vec<_> = m.into_iter().collect();
    v.sort_by_key(|(_, u)| std::cmp::Reverse(u.0));
    let exe = exe_jmena(mk);
    let hod = |x: f64| if bajty { kbs(x as u64) } else { z1(x) };
    let radky = v
        .iter()
        .map(|(i, (n, s, max, kdy_max))| {
            let jm = apps
                .get(*i as usize)
                .map_or(String::new(), |a| jmeno_app(mk, &a.0, &a.1, exe.get(&a.0).map(String::as_str)));
            json!([
                if jm.is_empty() { "(nikdo)".into() } else { jm },
                z1(f64::from(*n) * 100.0 / body.len().max(1) as f64),
                hod(s / f64::from(*n)),
                hod(*max),
                cas::text(*kdy_max)
            ])
        })
        .collect();
    Ok(json!({
        "vysvetleni": "Každých 10 s se zapíše, kdo bral nejvíc. prvni_pct = v jaké části času to byla tahle aplikace; hodnoty jen z těch chvil.",
        "jednotka": if bajty { "kB/s" } else { "%" },
        "aplikace": omez(&["aplikace", "prvni_pct", "prumer", "spicka", "cas_spicky"], radky, 25),
    }))
}

/// Najde aplikaci podle jména: (identita, jméno). Víc možností = výčet.
fn najdi_aplikaci(m: &Maska, nazev: &str) -> Result<(String, String), String> {
    let mut znam: BTreeMap<String, String> = BTreeMap::new();
    let mut nic = Vec::new();
    for p in nebo(bezici(m), &mut nic, "").unwrap_or_default() {
        znam.insert(p.identity_key, p.app_name);
    }
    for r in nebo(volej(|| sluzba::query_net_apps(cas::ted() - DEN)), &mut nic, "").unwrap_or_default() {
        let j = jmeno_app(m, &r.identity_key, &r.app_name, None);
        znam.entry(r.identity_key).or_insert(j);
    }
    for r in nebo(volej(sluzba::query_apps), &mut nic, "").unwrap_or_default() {
        let j = jmeno_app(m, &r.identity_key, &r.display_name, None);
        znam.entry(r.identity_key).or_insert(j);
    }
    let h = nazev.to_lowercase();
    let kandidati: Vec<(String, String)> = znam
        .into_iter()
        .map(|(k, j)| (k, m.text(&j)))
        .filter(|(k, j)| !k.is_empty() && j.to_lowercase().contains(&h))
        .collect();
    let presne: Vec<_> = kandidati.iter().filter(|(_, j)| j.to_lowercase() == h).collect();
    match (presne.as_slice(), kandidati.as_slice()) {
        ([x, ..], _) => Ok((*x).clone()),
        ([], [x]) => Ok(x.clone()),
        ([], []) => Err("takovou aplikaci Winsent nezná".into()),
        ([], v) => {
            let j: std::collections::BTreeSet<&str> = v.iter().map(|x| x.1.as_str()).take(20).collect();
            Err(format!("odpovídá víc aplikací, upřesni: {}", j.into_iter().collect::<Vec<_>>().join(", ")))
        }
    }
}

fn aplikace(m: &Maska, a: &Arg) -> Vysledek {
    let nazev = a.text("nazev").ok_or("chybí „nazev“")?;
    let (od, k) = a.usek(DEN, DEN + 3600)?;
    let (klic, jmeno) = najdi_aplikaci(m, nazev)?;
    let mut chyby = Vec::new();
    let useku = a.cislo("useku", 48, 300);
    let body = nebo(volej(|| sluzba::query_app_history(klic.clone(), od, k)), &mut chyby, "zátěž").unwrap_or_default();
    let mut u = Useky::novy(od, k, useku, 5);
    let ted = cas::ted();
    for b in &body {
        u.pridej(b.ts, 0, Some(b.cpu_pct.into()), vaha(ted - b.ts));
        u.pridej(b.ts, 1, Some(b.ws_bytes as f64 / 1_048_576.0), vaha(ted - b.ts));
        u.pridej(b.ts, 2, b.gpu_pct.map(f64::from), vaha(ted - b.ts));
        u.pridej(b.ts, 3, Some(b.disk_r_bps as f64 / 1024.0), vaha(ted - b.ts));
        u.pridej(b.ts, 4, Some(b.disk_w_bps as f64 / 1024.0), vaha(ted - b.ts));
    }
    let zatez = u.tabulka(&["cpu_pct", "ram_mb", "gpu_pct", "cteni_kBs", "zapis_kBs"].map(String::from));
    // Přenosy jsou objemy, ne rychlosti: v úseku se sčítají.
    let krok = ((k - od) as f64 / useku as f64).ceil().max(1.0) as i64;
    let mut prenosy: BTreeMap<i64, (u64, u64)> = BTreeMap::new();
    if let Some((_, b)) = nebo(volej(|| sluzba::query_net_history(klic.clone(), od, k)), &mut chyby, "přenosy") {
        for (ts, rx, tx) in b {
            let r = prenosy.entry((ts - od).div_euclid(krok).clamp(0, useku as i64 - 1)).or_default();
            r.0 += rx;
            r.1 += tx;
        }
    }
    let program = nebo(volej(sluzba::query_apps), &mut chyby, "programy")
        .and_then(|v| v.into_iter().find(|x| x.identity_key == klic));
    // Z mapy souborů jen role, velikost a kořen v programových složkách.
    let mapa = program.as_ref().and_then(|_| nebo(volej(|| sluzba::query_app_map(klic.clone())), &mut chyby, "složky")).unwrap_or_default();
    let zbytky = program.as_ref().filter(|p| p.missing_install)
        .and_then(|_| nebo(volej(|| sluzba::query_leftovers(klic.clone())), &mut chyby, "zbytky"));
    Ok(json!({
        "aplikace": jmeno,
        "program": program.map(|p| json!({
            "vydavatel": p.publisher,
            "verze": vero(&p.version),
            "nainstalovano": kdy(p.install_ts),
            "chybi_na_disku": p.missing_install,
            "chybi_odinstalator": p.uninstaller_missing,
            "zbytku_na_disku": zbytky.map(|z| z.len()),
            "slozky": tabulka(&["druh", "kde", "velikost_mb"], mapa.iter().filter(|x| x.role != "registry")
                .map(|x| json!([x.role, m.kratka_cesta(&x.path), x.size_bytes.map(mb)])).collect()),
        })),
        "zatez": zatez,
        "prenosy": tabulka(&["cas", "prijato_mb", "odeslano_mb"], prenosy.into_iter()
            .map(|(i, (r, t))| json!([cas::text(od + i * krok), mb(r), mb(t)])).collect()),
        "neprecteno": chyby,
    }))
}

// ─────────────────────────────── incidenty ───────────────────────────────

/// Detail od služby je JSON: rozbalí se, ať se maskují jednotlivé
/// hodnoty a ne text se zdvojenými lomítky.
fn detail(s: &Option<String>, zname: Option<&HashSet<String>>) -> Value {
    let mut v = match s.as_deref() {
        None | Some("") => return Value::Null,
        Some(t) => serde_json::from_str(t).unwrap_or_else(|_| json!(t)),
    };
    let Some(zname) = zname else { return v };
    let skryj = |j: &mut Value| {
        if j.as_str().is_some_and(|x| !x.is_empty() && !zname.contains(x)) {
            *j = json!(VLASTNI);
        }
    };
    if let Some(j) = v.get_mut("app") {
        skryj(j);
    }
    for t in v.get_mut("top").and_then(Value::as_array_mut).into_iter().flatten() {
        if let Some(j) = t.get_mut("name") {
            skryj(j);
        }
    }
    v
}

fn incidenty(m: &Maska, a: &Arg) -> Vysledek {
    let (od, k) = a.usek(30 * DEN, 366 * DEN)?;
    let limit = a.cislo("limit", 40, 200);
    let podrobne = a.ano("podrobne");
    let hledat = a.text("hledat");
    let mut chyby = Vec::new();
    let vlastni = nebo(volej(|| sluzba::query_incidents(500)), &mut chyby, "incidenty").unwrap_or_default();
    let windows = nebo(volej(|| sluzba::query_crash_reports(200)), &mut chyby, "hlášení Windows").unwrap_or_default();
    // Služba vrací jen nejnovější; prázdná tabulka by jinak tvrdila, že
    // v dávnějším úseku nic nespadlo.
    let strop = |n: usize, max: usize, nejstarsi: Option<i64>| nejstarsi.filter(|t| n >= max && *t > od).map(cas::text);
    let dal_nejde = [
        strop(vlastni.len(), 500, vlastni.iter().map(|i| i.ts).min()),
        strop(windows.len(), 200, windows.iter().map(|c| c.ts).min()),
    ];
    let v_useku = |ts: i64| (od..=k).contains(&ts);
    let zname = znama_jmena(m);
    let vlastni: Vec<Value> = vlastni
        .iter()
        .filter(|i| v_useku(i.ts))
        .map(|i| {
            let d = detail(&i.detail, zname.as_ref());
            let exe = d.get("name").and_then(Value::as_str);
            let vinik = i.culprit.as_deref().map(|c| jmeno_app(m, i.identity_key.as_deref().unwrap_or(""), c, exe));
            (i, vinik, d)
        })
        .filter(|(_, vinik, _)| sedi(m, &[vinik.as_deref().unwrap_or("")], hledat))
        .map(|(i, vinik, d)| json!([cas::text(i.ts), i.kind, vinik, kdy(i.window_from), kdy(i.window_to), d]))
        .collect();
    let windows: Vec<Value> = windows
        .iter()
        .filter(|c| v_useku(c.ts) && sedi(m, &[&c.app, &c.module], hledat))
        .map(|c| {
            let mut r = vec![json!(cas::text(c.ts)), json!(c.app), json!(c.module), json!(c.repeats), json!(c.summary), json!(c.detail)];
            if podrobne {
                r.push(json!(c.raw));
            }
            Value::Array(r)
        })
        .collect();
    let mut sl = vec!["cas", "program", "modul", "opakovani", "souhrn", "podrobnosti"];
    if podrobne {
        sl.push("puvodni_text");
    }
    Ok(json!({
        "od": cas::text(od),
        "zaznamy_sahaji_jen_do": { "winsent": dal_nejde[0], "windows": dal_nejde[1] },
        "winsent": omez(&["cas", "druh", "vinik", "okno_od", "okno_do", "podrobnosti"], vlastni, limit),
        "windows": omez(&sl, windows, limit),
        "neprecteno": chyby,
    }))
}

fn vypis_padu(_: &Maska, a: &Arg) -> Vysledek {
    let program = a.text("program").ok_or("chybí „program“")?;
    if program.contains(['\\', '/', ':', '*', '?']) || program.chars().count() > 100 {
        return Err("„program“ je jen jméno souboru, například hra.exe".into());
    }
    let ts = a.cas("kdy")?.ok_or("chybí „kdy“")?;
    // Cesta k výpisu se nezadává: služba hledá sama, jen ve složkách
    // výpisů a jen kolem zadaného času.
    let t = volej(|| sluzba::query_incident_dumps(program.to_string(), ts, String::new())).map_err(chyba)?;
    if t.trim().is_empty() {
        return Ok(json!({ "vypisy": null, "poznamka": "Kolem toho času žádný výpis paměti není." }));
    }
    Ok(json!({ "vypisy": maska::dlouhy(&t) }))
}

fn udalosti(m: &Maska, a: &Arg) -> Vysledek {
    let (od, k) = a.usek(DEN, 31 * DEN)?;
    let mut r = volej(|| sluzba::query_events(od, k)).map_err(chyba)?;
    r.sort_by_key(|e| std::cmp::Reverse(e.ts));
    let zname = znama_jmena(m);
    let radky = r.iter().map(|e| json!([cas::text(e.ts), e.kind, e.pid, detail(&e.detail, zname.as_ref())])).collect();
    Ok(omez(&["cas", "druh", "pid", "podrobnosti"], radky, a.cislo("limit", 60, 300)))
}

// ─────────────────────────────── hardware ───────────────────────────────

/// Třídy, kde jméno zařízení dává ovladač nebo výrobce. U ostatních
/// (sluchátka, telefony, tiskárny, televize v síti) ho může dát majitel —
/// „AirPods – Jana“ — a zůstane jen druh.
fn jmeno_od_vyrobce(trida: &str) -> bool {
    [
        "battery", "biometric", "cdrom", "computer", "diskdrive", "display", "extension", "firmware",
        "hdc", "hidclass", "keyboard", "media", "monitor", "mouse", "net", "ports", "processor",
        "scsiadapter", "securitydevices", "smartcardreader", "softwarecomponent", "system", "usb",
        "usbdevice", "volume", "volumesnapshot",
    ]
    .contains(&trida.to_lowercase().as_str())
}

/// Spárovaná zařízení Bluetooth mají jméno od majitele v každé třídě.
fn bluetooth(id: &str) -> bool {
    let id = id.to_uppercase();
    id.contains("BTH") || id.contains("BLUETOOTH")
}

fn jmeno_zarizeni(jmeno: &str, trida: &str, popis_tridy: &str, skryt: bool) -> String {
    if !skryt && jmeno_od_vyrobce(trida) {
        return jmeno.to_string();
    }
    format!("({})", if popis_tridy.is_empty() { trida } else { popis_tridy })
}

/// Disk a jeho SMART. Sériové číslo je údaj o majiteli (záruka,
/// registrace), ven jde jen s vypnutou ochranou.
fn zdravi_disku(m: &Maska, d: &core_types::proc::DiskHealthRow) -> Value {
    let mut o = json!({
        "disk": d.index, "model": d.model, "firmware": d.firmware, "velikost_gb": gb(d.velikost),
        "pripojeni": [&d.sbernice, &d.rozhrani, &d.rozhrani_max], "ssd": d.ssd, "otacky": d.otacky,
        "stav": match d.stav { 1 => "v pořádku", 2 => "pozor", 3 => "špatný", _ => "neznámý" },
        "duvody": d.duvody, "spi": d.spi, "zmereno": d.zmereno_ts.map(cas::text),
        "teplota_c": d.temp_c, "teplota_mez_c": d.temp_mez, "teplota_nejvyssi_c": d.temp_nejvyssi,
        "opotrebeni_pct": d.used_pct, "rezerva_pct": d.spare_pct, "hodin": d.power_on_hours,
        "zapnuti": d.zapnuti, "nahla_vypnuti": d.nahla_vypnuti,
        "zapsano_gb": d.zapsano.map(gb), "precteno_gb": d.precteno.map(gb),
        "chyby_dat": d.chyby_dat, "kriticke_priznaky": d.critical, "funkce": d.funkce,
        "oddily": d.oddily.iter().map(|o| json!([o.pismeno, o.druh, gb(o.delka)])).collect::<Vec<_>>(),
        "smart": tabulka(&["id", "hodnota", "nejhorsi", "prah", "raw"], d.atributy.iter()
            .map(|a| json!([format!("{:02X}", a.id), a.hodnota, a.nejhorsi, a.prah, a.raw])).collect()),
    });
    if let Some(o) = o.as_object_mut() {
        if !d.bez_smart.is_empty() {
            o.insert("smart_chybi".into(), json!(d.bez_smart));
        }
        if m.je_otevrena() {
            o.insert("seriove_cislo".into(), json!(d.seriove));
        }
        o.retain(|_, v| !v.is_null());
    }
    o
}

/// Nízký takt něco znamená jen při zátěži (stejná mez jako u měření
/// procesů). V klidu procesor šetří a odpověď je „neví se“.
fn zpomaluje(pod_maximem: bool, zatez_pct: Option<f32>) -> Option<bool> {
    zatez_pct.filter(|z| *z > 50.0).map(|_| pod_maximem)
}

fn hardware(m: &Maska, a: &Arg) -> Vysledek {
    let mut chyby = Vec::new();
    let s = nebo(volej(sluzba::query_sys_info), &mut chyby, "sestava");
    let h = nebo(volej(sluzba::query_hardware), &mut chyby, "hardware");
    let v = nebo(volej(sluzba::query_volumes), &mut chyby, "svazky");
    if s.is_none() && h.is_none() && v.is_none() {
        return Err(chyby.join("; "));
    }
    let zatez = volej(sluzba::query_system).ok().map(|s| s.cpu_pct);
    let vse = a.ano("vsechna_zarizeni");
    let zarizeni = h.as_ref().map(|h| {
        let mut tridy: BTreeMap<&str, usize> = BTreeMap::new();
        for d in &h.devices {
            *tridy.entry(if d.class_desc.is_empty() { &d.class } else { &d.class_desc }).or_default() += 1;
        }
        // Jméno skupiny může pocházet z kteréhokoliv jejího člena.
        let skryte: HashSet<&str> = h.devices.iter()
            .filter(|d| bluetooth(&d.hardware_id) || bluetooth(&d.group_key) || !jmeno_od_vyrobce(&d.class))
            .map(|d| d.group_key.as_str())
            .collect();
        let mut videne = HashSet::new();
        let radky = h.devices.iter()
            .filter(|d| d.problem_code != 0 || vse)
            // Jedna myš je šestnáct zařízení; stačí jednou.
            .filter(|d| d.problem_code != 0 || videne.insert(d.group_key.as_str()))
            .map(|d| {
                let jmeno = if m.je_otevrena() { d.name.clone() } else { jmeno_zarizeni(&d.name, &d.class, &d.class_desc, skryte.contains(d.group_key.as_str())) };
                json!([jmeno, d.class, d.manufacturer, ver(&d.driver_version), d.driver_date, d.problem_code])
            })
            .collect::<Vec<_>>();
        json!({
            "pocty_podle_tridy": tridy,
            "s_problemem": h.devices.iter().filter(|d| d.problem_code != 0).count(),
            "seznam": omez(&["jmeno", "trida", "vyrobce", "ovladac", "datum", "kod_problemu"], radky, 250),
        })
    });
    let (svazky, zdravi) = v.unwrap_or_default();
    Ok(json!({
        "procesor": s.as_ref().map(|s| json!({
            "jmeno": s.cpu_name, "jader": s.physical_cores, "vlaken": s.logical_cores,
            "zakladni_mhz": s.cpu_base_mhz, "l1_kb": s.l1_kb, "l2_kb": s.l2_kb, "l3_kb": s.l3_kb,
        })),
        "teplota_procesoru": h.as_ref().map(|h| json!({
            "c": z1o(h.cpu_thermal.celsius), "zdroj": h.cpu_thermal.temp_source, "zpomaluje": zpomaluje(h.cpu_thermal.throttling, zatez),
        })),
        "pamet": s.as_ref().map(|s| json!({
            "slotu": s.ram_slots,
            "moduly": tabulka(&["slot", "mb", "typ", "bezi_MTs", "umi_MTs", "vyrobce", "oznaceni"], s.ram_modules.iter()
                .map(|r| json!([r.slot, r.size_mb, r.mem_type, r.configured_mts, r.speed_mts, r.manufacturer, r.part_number])).collect()),
        })),
        "grafika": s.as_ref().and_then(|s| s.gpu_name.clone()),
        "deska": h.as_ref().map(|h| json!({
            "vyrobce": h.board.manufacturer, "model": h.board.product, "revize": ver(&h.board.version),
            "sestava": h.board.system_product, "vyrobce_sestavy": h.board.system_manufacturer,
            "bios": ver(&h.board.bios_version), "bios_vyrobce": h.board.bios_vendor, "bios_datum": h.board.bios_date,
        })),
        "baterie": h.as_ref().and_then(|h| h.battery.as_ref()).map(|b| json!({
            "pct": b.percent, "v_siti": b.ac_online, "nabiji": b.charging, "zbyva_s": b.remaining_s,
            "opotrebeni_pct": z1o(b.wear_pct), "cyklu": b.cycles, "navrh_mwh": b.design_mwh, "plna_mwh": b.full_mwh,
        })),
        "obrazovky": tabulka(&["jmeno", "adapter", "sirka", "vyska", "hz", "hlavni"], crate::display::displays().iter()
            .map(|d| json!([d.monitor, d.adapter, d.width, d.height, d.refresh_hz, d.primary])).collect()),
        "disky": zdravi.iter().map(|d| zdravi_disku(m, d)).collect::<Vec<_>>(),
        "svazky": tabulka(&["pismeno", "nazev", "system", "celkem_gb", "volno_gb", "pevny", "disk"], svazky.iter()
            .map(|v| json!([v.letter.to_string(), m.je_otevrena().then_some(&v.label), v.fs, gb(v.total_bytes), gb(v.free_bytes), v.fixed, v.disk_index])).collect()),
        "strankovaci_soubor": h.as_ref().and_then(|h| h.pagefile.as_ref())
            .map(|p| json!({ "mb": p.size_mb, "pouzito_mb": p.used_mb, "spicka_mb": p.peak_mb })),
        "zarizeni": zarizeni,
        "neprecteno": chyby,
    }))
}

fn ovladace(m: &Maska, a: &Arg) -> Vysledek {
    let r = volej(sluzba::query_drivers).map_err(chyba)?;
    let vse = a.ano("vsechny");
    let skryte: HashSet<&str> = r
        .drivers
        .iter()
        .filter(|d| bluetooth(&d.group_key) || !jmeno_od_vyrobce(&d.class))
        .map(|d| d.group_key.as_str())
        .collect();
    let mut videne = HashSet::new();
    let radky = r
        .drivers
        .iter()
        .filter(|d| vse || d.third_party || d.problem_code != 0)
        .filter(|d| d.problem_code != 0 || videne.insert((d.group_key.as_str(), d.version.as_str(), d.provider.as_str())))
        .map(|d| {
            let jmeno = if m.je_otevrena() { d.device.clone() } else { jmeno_zarizeni(&d.device, &d.class, &d.class_desc, skryte.contains(d.group_key.as_str())) };
            json!([jmeno, d.class, d.provider, ver(&d.version), d.date, d.inf, d.problem_code])
        })
        .collect();
    Ok(json!({
        "cizich": r.third_party,
        "s_problemem": r.with_problem,
        "ovladace": omez(&["zarizeni", "trida", "dodavatel", "verze", "datum", "inf", "kod_problemu"], radky, 250),
    }))
}

// ─────────────────────────────── síť ───────────────────────────────

fn zeme_adres(adresy: Vec<String>) -> HashMap<String, String> {
    let mut a: Vec<String> = adresy.into_iter().filter(|a| !a.is_empty()).collect::<HashSet<_>>().into_iter().collect();
    a.sort_unstable();
    let mut z = HashMap::new();
    for kus in a.chunks(2000) {
        let kody = crate::geo::geo_zeme(kus.to_vec());
        z.extend(kus.iter().cloned().zip(kody).filter_map(|(a, k)| Some((a, k?))));
    }
    z
}

fn server(jmeno: &Option<String>) -> Value {
    jmeno.as_deref().filter(|j| !j.is_empty()).map_or(Value::Null, |j| json!(maska::sit(j)))
}

fn sit(m: &Maska, a: &Arg) -> Vysledek {
    let mut chyby = Vec::new();
    let mut net = nebo(volej(sluzba::query_network), &mut chyby, "spojení").unwrap_or_default();
    let exe = exe_jmena(m);
    for x in &mut net {
        x.app_name = jmeno_app(m, &x.identity_key, &x.app_name, exe.get(&x.identity_key).map(String::as_str));
    }
    let zeme = zeme_adres(net.iter().flat_map(|x| &x.conns).map(|c| c.remote.clone()).collect());
    if let Some(h) = a.text("aplikace") {
        let vybrane: Vec<_> = net.iter().filter(|x| sedi(m, &[&x.app_name], Some(h))).collect();
        if vybrane.is_empty() {
            return Err("taková aplikace teď žádné spojení nemá".into());
        }
        let radky = vybrane
            .iter()
            .flat_map(|x| x.conns.iter().map(move |c| (x, c)))
            .map(|(x, c)| {
                json!([
                    x.app_name, c.pid, c.proto, m.mistni(&c.local), c.local_port, maska::sit(&c.remote), c.remote_port,
                    zeme.get(&c.remote), server(&c.remote_name), c.state
                ])
            })
            .collect();
        return Ok(omez(
            &["aplikace", "pid", "protokol", "mistni", "mistni_port", "vzdalena", "vzdaleny_port", "zeme", "server", "stav"],
            radky,
            a.cislo("limit", 200, 500),
        ));
    }
    let c = nebo(volej(sluzba::query_connection), &mut chyby, "připojení");
    if net.is_empty() && c.is_none() {
        return Err(chyby.join("; "));
    }
    let ip = |v: &[String]| v.iter().map(|x| maska::sit(x)).collect::<Vec<_>>();
    Ok(json!({
        "adaptery": c.as_ref().map(|c| tabulka(&["jmeno", "druh", "popis", "pripojeny", "rychlost_mbps", "mac", "dhcp", "adresy", "brany", "dns"], c.adapters.iter()
            .map(|a| json!([a.name, a.kind, a.description, a.up, a.link_mbps, maska::sit(&a.mac), a.dhcp, ip(&a.ips), ip(&a.gateways), ip(&a.dns)])).collect())),
        "wifi": c.as_ref().filter(|c| c.wifi_present).map(|c| json!({
            "pripojeno": c.wifi_connection.as_ref().map(|w| json!({ "sit": w.ssid, "signal_pct": w.signal_pct, "zabezpecena": w.secured })),
            "v_dosahu": tabulka(&["sit", "signal_pct", "zabezpecena"], c.wifi_networks.iter()
                .map(|w| json!([w.ssid, w.signal_pct, w.secured])).collect()),
        })),
        "aplikace": omez(&["aplikace", "procesu", "spojeni", "nasloucha", "prijem_kBs", "odesilani_kBs", "nasloucha_na_portech", "zeme"], net.iter().map(|x| {
            let mut porty: Vec<u16> = x.conns.iter().filter(|c| c.remote_port == 0 && c.local_port < 49152).map(|c| c.local_port).collect();
            porty.sort_unstable();
            porty.dedup();
            porty.truncate(20);
            let staty: std::collections::BTreeSet<_> = x.conns.iter().filter_map(|c| zeme.get(&c.remote)).collect();
            json!([x.app_name, x.proc_count, x.established, x.listening, kbs(x.rx_bps), kbs(x.tx_bps), porty, staty])
        }).collect(), a.cislo("limit", 150, 500)),
        "neprecteno": chyby,
    }))
}

fn mistni_sit(m: &Maska, _: &Arg) -> Vysledek {
    let p = crate::lan::precti()?;
    let sit = p.site.iter().find(|s| s.index == p.vybrana).ok_or("počítač není v žádné místní síti")?;
    // Jména dávají zařízením lidé („Petrův iPhone“), proto jen po vypnutí
    // ochrany; druh, výrobce a model stačí k tomu, aby šlo poznat, co to je.
    let jmeno = |j: &Option<String>| m.je_otevrena().then(|| j.clone()).flatten();
    let radky = p
        .zarizeni
        .iter()
        .map(|z| {
            json!([
                if z.ja { m.mistni(&z.ip) } else { maska::sit(&z.ip) },
                z.druh,
                z.ja,
                z.brana,
                z.online,
                z.vyrobce,
                z.vyrobce_hlasi,
                z.model,
                jmeno(&z.jmeno),
                z.nahodna_mac,
                z.sluzby.iter().map(|s| s.nazev.as_str()).collect::<Vec<_>>(),
                matches!(z.poznano, Some("windows" | "krabicka" | "soukroma")),
            ])
        })
        .collect();
    Ok(json!({
        "sit": {
            "druh": match sit.kategorie { Some(0) => "veřejná", Some(1) => "soukromá", Some(2) => "doménová", _ => "neznámá" },
            "pripojeni": sit.druh,
            "rychlost_mbps": sit.rychlost_mbps,
            "prohledana": p.hledano_ts.is_some(),
        },
        "zarizeni": omez(
            &["adresa", "druh", "tenhle_pocitac", "smerovac", "v_siti", "vyrobce_karty", "vyrobce", "model", "jmeno", "vymyslena_mac", "sluzby", "druh_jen_odhad"],
            radky,
            300,
        ),
        "jmena_skryta": !m.je_otevrena(),
    }))
}

fn sit_historie(m: &Maska, a: &Arg) -> Vysledek {
    let (od, _) = a.usek(DEN, DEN + 3600)?;
    let mut apps = volej(|| sluzba::query_net_apps(od)).map_err(chyba)?;
    let exe = exe_jmena(m);
    for x in &mut apps {
        x.app_name = jmeno_app(m, &x.identity_key, &x.app_name, exe.get(&x.identity_key).map(String::as_str));
    }
    let jedna = a.text("aplikace");
    apps.retain(|x| sedi(m, &[&x.app_name], jedna));
    if apps.is_empty() && jedna.is_some() {
        return Err("taková aplikace v tomhle úseku nic nepřenesla".into());
    }
    apps.sort_by_key(|x| std::cmp::Reverse(x.rx + x.tx));
    let mut chyby = Vec::new();
    let jmena: HashMap<&str, &str> = apps.iter().map(|x| (x.identity_key.as_str(), x.app_name.as_str())).collect();
    let mut mista = nebo(volej(|| sluzba::query_net_mista(od)), &mut chyby, "servery").unwrap_or_default();
    mista.retain(|r| jmena.contains_key(r.0.as_str()));
    mista.sort_by_key(|r| std::cmp::Reverse(r.1.rx + r.1.tx));
    let staty = zeme_adres(mista.iter().map(|r| r.1.adresa.clone()).collect());
    let jmeno = |klic: &str| jmena.get(klic).copied().unwrap_or("—");
    let mut zeme: HashMap<&str, (u64, u64, HashSet<&str>, HashMap<&str, u64>)> = HashMap::new();
    for (klic, c, _) in &mista {
        let z = zeme.entry(staty.get(&c.adresa).map_or("místní síť nebo neznámo", String::as_str)).or_default();
        z.0 += c.rx;
        z.1 += c.tx;
        z.2.insert(&c.adresa);
        *z.3.entry(jmeno(klic)).or_default() += c.rx + c.tx;
    }
    let celkem = apps.iter().fold((0, 0), |a, x| (a.0 + x.rx, a.1 + x.tx));
    let v_zemich = zeme.values().fold((0, 0), |a, z| (a.0 + z.0, a.1 + z.1));
    let mut z: Vec<_> = zeme.into_iter().collect();
    z.sort_by_key(|(_, v)| std::cmp::Reverse(v.0 + v.1));
    Ok(json!({
        "od": cas::text(od),
        "prijato_mb": mb(celkem.0),
        "odeslano_mb": mb(celkem.1),
        "aplikace": omez(&["aplikace", "vydavatel", "prijato_mb", "odeslano_mb", "naposledy"], apps.iter()
            .map(|x| json!([x.app_name, x.publisher, mb(x.rx), mb(x.tx), cas::text(x.last_ts)])).collect(), a.cislo("limit", 60, 300)),
        "zeme_serveru": tabulka(&["zeme", "prijato_mb", "odeslano_mb", "serveru", "nejvic_aplikace"], z.iter().map(|(k, v)| {
            let mut kdo: Vec<_> = v.3.iter().collect();
            kdo.sort_by(|a, b| b.1.cmp(a.1));
            json!([k, mb(v.0), mb(v.1), v.2.len(), kdo.iter().take(4).map(|x| x.0).collect::<Vec<_>>()])
        }).collect()),
        "servery": omez(&["aplikace", "adresa", "server", "port", "zeme", "prijato_mb", "odeslano_mb", "naposledy"], mista.iter()
            .map(|(k, c, ts)| json!([jmeno(k), maska::sit(&c.adresa), server(&c.jmeno), c.port, staty.get(&c.adresa), mb(c.rx), mb(c.tx), cas::text(*ts)]))
            .collect(), a.cislo("limit", 100, 500)),
        // Služba si drží jen největší protějšky; zbytek ať je vidět.
        "drobna_spojeni_bez_serveru_mb": [mb(celkem.0.saturating_sub(v_zemich.0)), mb(celkem.1.saturating_sub(v_zemich.1))],
        "poznamka": "Velké sítě (Cloudflare, Fastly) mají jednu adresu po celém světě; země u nich znamená sídlo firmy.",
        "neprecteno": chyby,
    }))
}

// ─────────────────────────────── programy ───────────────────────────────

fn programy(m: &Maska, a: &Arg) -> Vysledek {
    let mut r = volej(sluzba::query_apps).map_err(chyba)?;
    for x in &mut r {
        x.display_name = jmeno_app(m, &x.identity_key, &x.display_name, None);
    }
    let vse = a.ano("i_systemove");
    r.retain(|x| (vse || !(x.is_update || x.system_package)) && sedi(m, &[&x.display_name, x.publisher.as_deref().unwrap_or("")], a.text("hledat")));
    r.sort_by_key(|x| x.display_name.to_lowercase());
    let bezely: HashMap<String, i64> = volej(|| sluzba::query_recent_apps(cas::ted() - 30 * DEN)).unwrap_or_default().into_iter().collect();
    let radky = r
        .iter()
        .map(|x| {
            let mut pozn = Vec::new();
            for (je, co) in [
                (x.missing_install, "na disku chybí"),
                (x.uninstaller_missing, "chybí odinstalátor"),
                (x.no_remove, "nejde odebrat"),
                (x.is_update, "aktualizace"),
                (x.system_package, "součást Windows"),
                (x.security_product, "bezpečnostní program"),
            ] {
                if je {
                    pozn.push(co);
                }
            }
            json!([
                x.display_name,
                x.publisher,
                vero(&x.version),
                kdy(x.install_ts).as_str().map(|s| s[..10.min(s.len())].to_string()),
                x.kind,
                kdy(bezely.get(&x.identity_key).copied()),
                pozn.join(", ")
            ])
        })
        .collect();
    Ok(omez(
        &["program", "vydavatel", "verze", "nainstalovano", "druh", "naposledy_bezel_30_dni", "poznamka"],
        radky,
        a.cislo("limit", 250, 1000),
    ))
}

const VE_SLOZCE: &str = "(soubor ve složce Po spuštění)";

/// Ve složce Po spuštění leží zástupci programů, ale i dokumenty
/// a skripty, které pojmenoval člověk.
fn zastupce_programu(jmeno: &str, soubor: &str) -> bool {
    let s = soubor.trim_matches('"').to_lowercase();
    (s.ends_with(".lnk") || s.ends_with(".exe")) && !maska::jmeno_dokumentu(jmeno) && !maska::jmeno_dokumentu(&s)
}

fn po_spusteni(m: &Maska, a: &Arg) -> Vysledek {
    let vse = a.ano("i_systemove");
    let mut r = volej(sluzba::query_startup).map_err(chyba)?;
    let systemovych = r.iter().filter(|x| x.system).count();
    for x in &mut r {
        x.app_name = x.app_name.take().map(|j| jmeno_app(m, x.identity_key.as_deref().unwrap_or(""), &j, None));
        if !m.je_otevrena() && x.source.starts_with("folder") && !zastupce_programu(&x.name, &x.command) {
            x.name = VE_SLOZCE.into();
        }
    }
    r.retain(|x| (vse || !x.system) && sedi(m, &[&x.name, x.app_name.as_deref().unwrap_or("")], a.text("hledat")));
    let radky = r
        .iter()
        .map(|x| json!([x.name, x.app_name, x.publisher, x.source, x.enabled, x.running, x.command, x.system_reason.as_ref().or(x.caution.as_ref())]))
        .collect();
    let mut t = omez(
        &["polozka", "aplikace", "vydavatel", "zdroj", "spousti_se_samo", "bezi", "prikaz", "poznamka"],
        radky,
        400,
    );
    t["systemovych_celkem"] = json!(systemovych);
    Ok(t)
}

// ─────────────────────────────── zabezpečení a účty ───────────────────────────────

/// Prázdná verze je od služby značka „čip tu je, stav se nezjistil“.
fn tpm(t: &Option<(bool, String)>) -> Value {
    match t {
        None => Value::Null,
        Some((_, v)) if v.is_empty() => json!({ "pritomny": true, "zapnuty": "nezjištěno" }),
        Some((ano, v)) => json!({ "pritomny": true, "zapnuty": ano, "verze": ver(v) }),
    }
}

fn zabezpeceni(m: &Maska, _: &Arg) -> Vysledek {
    let r = volej(sluzba::query_security).map_err(chyba)?;
    let casy: HashMap<(String, String), i64> = volej(|| sluzba::query_perm_use_totals(30))
        .unwrap_or_default()
        .into_iter()
        .map(|(app, cap, s)| ((app, cap), s))
        .collect();
    let (pr, os) = (&r.protection, &r.protection.os);
    // Verze téže aplikace dohromady: ConsentStore má záznam za každou.
    let mut skupiny: BTreeMap<(&str, &str), (bool, bool, bool, Option<i64>, i64, String)> = BTreeMap::new();
    for x in &r.permissions {
        let klic = if x.group_key.is_empty() { &x.app } else { &x.group_key };
        let jmeno = if x.app_name.is_empty() { m.kratka_cesta(&x.app) } else { x.app_name.clone() };
        let s = skupiny.entry((x.capability.as_str(), klic.as_str())).or_insert((false, false, false, None, 0, jmeno));
        // Povolení a vynucení podle naposledy použité verze.
        if s.3.is_none() || x.last_used > s.3 {
            (s.0, s.1) = (x.allow, x.enforced);
        }
        s.2 |= x.in_use;
        s.3 = s.3.max(x.last_used);
        s.4 += casy.get(&(x.app.clone(), x.capability.clone())).copied().unwrap_or(0);
    }
    let mut opravneni: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    for ((cap, _), (allow, vynuceno, ted, naposledy, s, jmeno)) in skupiny {
        opravneni.entry(cap).or_default().push(json!([jmeno, allow, vynuceno, ted, kdy(naposledy), z1(s as f64 / 60.0)]));
    }
    Ok(json!({
        "windows": {
            "system": os.product, "oznaceni": os.display_version, "sestaveni": format!("{}.{}", os.build, os.ubr), "architektura": os.arch,
            "nainstalovano": kdy(os.install_ts),
            "aktualizace_hledany": kdy(os.update_last_search),
            "aktualizace_instalovany": kdy(os.update_last_install),
            "aktualizace_vypnute": os.update_service_start == Some(4) || os.update_disabled_by_policy,
        },
        "antiviry": tabulka(&["jmeno", "bezi", "aktualni_definice", "zbytek_po_odinstalaci"], pr.av.iter().map(|x| json!([x.0, x.1, x.2, x.3])).collect()),
        "defender": pr.defender.map(|d| json!({ "ochrana_v_realnem_case": d.0, "definice_stare_dni": d.1, "rychly_sken_pred_dny": d.2 })),
        "firewall": { "domena": pr.fw_domain, "privatni": pr.fw_private, "verejna": pr.fw_public },
        "uac": { "zapnute": pr.uac_enabled, "uroven_vyzvy": pr.uac_admin_prompt },
        "secure_boot": pr.secure_boot,
        "tpm": tpm(&pr.tpm),
        // Prázdno = Windows neodpověděly, ne „nešifrováno“.
        "sifrovani": if pr.encryption.is_empty() { json!("nezjištěno") } else { json!(pr.encryption.iter().map(|(p, s)| json!([p, match s { 0 => "nešifrováno", 1 => "chráněno", _ => "jiný stav" }])).collect::<Vec<_>>()) },
        "opravneni": {
            "sloupce": ["aplikace", "povoleno", "windows_zakaz_vynuti", "pouziva_ted", "naposledy", "minut_za_30_dni"],
            "podle_druhu": opravneni,
        },
    }))
}

fn ucty(m: &Maska, _: &Arg) -> Vysledek {
    let r = volej(sluzba::query_users).map_err(chyba)?;
    // Kdo je přihlášený, služba neví: běží mimo jeho relaci.
    let prihlaseny = crate::current_user_name();
    let radky = r
        .users
        .iter()
        .enumerate()
        .map(|(i, u)| {
            json!([
                if m.je_otevrena() || maska::vestaveny_ucet(&u.name) { u.name.clone() } else { format!("účet {}", i + 1) },
                u.name.eq_ignore_ascii_case(&prihlaseny),
                u.admin,
                u.disabled,
                u.locked,
                u.password_not_required,
                u.microsoft,
                kdy(Some(u.last_logon)),
                u.logons
            ])
        })
        .collect();
    let lide = m.je_otevrena().then(|| {
        tabulka(&["ucet", "cele_jmeno", "popis", "sid"], r.users.iter().map(|u| json!([u.name, u.full_name, u.comment, u.sid])).collect())
    });
    Ok(json!({
        "jmena": lide,
        "ucty": tabulka(&["ucet", "prihlaseny", "spravce", "zakazany", "zamceny", "heslo_nevyzadovano", "microsoft", "posledni_prihlaseni", "prihlaseni"], radky),
        "spravci_mimo_pocitac": r.foreign_admins.iter().map(|f| json!([f.kind, m.je_otevrena().then_some(&f.name)])).collect::<Vec<_>>(),
    }))
}

// ─────────────────────────────── úklid a zásahy ───────────────────────────────

fn typ_souboru(cesta: &str) -> String {
    let j = cesta.rsplit(['\\', '/']).next().unwrap_or("");
    match j.rsplit_once('.') {
        Some((_, p)) if (1..=5).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphanumeric()) => format!(".{}", p.to_lowercase()),
        _ => "bez přípony".into(),
    }
}

fn uklid(m: &Maska, _: &Arg) -> Vysledek {
    let (indexy, bezi, r) = volej(sluzba::query_cleanup).map_err(chyba)?;
    let indexy = tabulka(&["svazek", "zaznamu", "hotovo", "chyba"], indexy.iter().map(|i| json!([i.0.to_string(), i.1, i.2, i.3])).collect());
    let Some(r) = r else {
        return Ok(json!({ "analyza_bezi": bezi, "index": indexy, "poznamka": "Analýza zatím neproběhla; spouští se v aplikaci na stránce Files." }));
    };
    let po_typech = |v: &mut dyn Iterator<Item = (String, u64)>| {
        let mut t: HashMap<String, (u32, u64)> = HashMap::new();
        for (typ, b) in v {
            let x = t.entry(typ).or_default();
            x.0 += 1;
            x.1 += b;
        }
        let mut t: Vec<_> = t.into_iter().collect();
        t.sort_by_key(|x| std::cmp::Reverse(x.1 .1));
        omez(&["typ", "pocet", "mb"], t.iter().map(|(t, (n, b))| json!([t, n, mb(*b)])).collect(), 30)
    };
    let jmeno = |c: &str| if m.je_otevrena() { c.to_string() } else { typ_souboru(c) };
    let soubory = m.je_otevrena().then(|| json!({
        "duplicity": omez(&["mb", "cesty"], r.dups.iter().map(|(b, c)| json!([mb(*b), c])).collect(), 200),
        "prazdne": omez(&["cesta"], r.zero_byte.iter().map(|c| json!([c])).collect(), 200),
    }));
    Ok(json!({
        "soubory": soubory,
        "dokonceno": kdy(Some(r.finished_ts)),
        "analyza_bezi": bezi,
        "index": indexy,
        "duplicity": {
            "skupin": r.dups.len(),
            "zbytecne_mb": mb(r.dups.iter().map(|(b, c)| b * c.len().saturating_sub(1) as u64).sum()),
            "podle_typu": po_typech(&mut r.dups.iter().map(|(b, c)| (typ_souboru(c.first().map_or("", |x| x)), b * c.len().saturating_sub(1) as u64))),
        },
        "prazdnych_souboru": r.zero_byte.len(),
        "docasne": tabulka(&["kde", "mb"], r.junk.iter().map(|(c, b)| json!([m.kratka_cesta(c), mb(*b)])).collect()),
        "nejvetsi_soubory": tabulka(&["svazek", "soubor", "mb"], r.big_files.iter().map(|(d, c, b)| json!([d.to_string(), jmeno(c), mb(*b)])).collect()),
        "nejvetsi_slozky": tabulka(&["kde", "mb"], r.big_dirs.iter().map(|(_, c, b)| json!([m.kratka_cesta(c), mb(*b)])).collect()),
    }))
}

const JEN_BEZ_OCHRANY: &str = "Tohle jde jen s vypnutou ochranou osobních údajů (Winsent → Nastavení → Claude). Vypnout ji může jen uživatel.";

fn soubory(m: &Maska, a: &Arg) -> Vysledek {
    if !m.je_otevrena() {
        return Err(JEN_BEZ_OCHRANY.into());
    }
    let hledat = a.text("hledat").ok_or("chybí „hledat“")?;
    let disk = a.text("disk").and_then(|d| d.chars().next());
    let (svazky, _, _) = volej(sluzba::query_cleanup).map_err(chyba)?;
    let mut chyby = Vec::new();
    let mut radky = Vec::new();
    for (d, ..) in svazky.iter().filter(|s| disk.is_none_or(|d| d.eq_ignore_ascii_case(&s.0))) {
        let r = nebo(volej(|| sluzba::search_files(*d, hledat.to_string(), 300)), &mut chyby, &format!("disk {d}"));
        radky.extend(r.unwrap_or_default().iter().map(|f| json!([f.path, f.attrs & 0x10 != 0, f.size_bytes.map(mb)])));
    }
    let mut t = omez(&["cesta", "slozka", "mb"], radky, a.cislo("limit", 100, 600));
    t["neprecteno"] = json!(chyby);
    Ok(t)
}

fn zasahy(m: &Maska, a: &Arg) -> Vysledek {
    let r = volej(|| sluzba::query_audit(500)).map_err(chyba)?;
    // Sondy z vlastních kontrol nic nedělají.
    const SONDY: [&str; 3] = ["test_op", "test_toggle", "check_proc"];
    // U ostatních akcí je cílem uživatelův soubor.
    const BEZ_SOUBORU: [&str; 4] = ["startup_toggle", "uninstall", "purge_ghost", "kill"];
    let radky = r
        .iter()
        .filter(|x| !SONDY.contains(&x.action.as_str()))
        .map(|x| {
            let cil = |t: &str| if !m.je_otevrena() && t.starts_with("folder") { VE_SLOZCE.into() } else if BEZ_SOUBORU.contains(&x.action.as_str()) { t.to_string() } else { m.kratka_cesta(t) };
            json!([cas::text(x.ts), x.action, cil(&x.target), x.class, x.verdict, x.deny_reason.as_deref().map(cil), x.outcome])
        })
        .collect();
    Ok(omez(&["cas", "akce", "cil", "trida", "verdikt", "duvod_odmitnuti", "vysledek"], radky, a.cislo("limit", 60, 500)))
}

// ─────────────────────────────── vývojářské nástroje ───────────────────────────────

/// Balíček s „@firma/“ bývá z firemního registru; vyjmenované jsou veřejné.
fn verejny_npm(jmeno: &str) -> bool {
    const ZNAME: [&str; 30] = [
        "@angular", "@anthropic-ai", "@openai", "@google", "@github", "@vue", "@nestjs", "@tauri-apps", "@expo",
        "@ionic", "@vercel", "@cloudflare", "@microsoft", "@azure", "@babel", "@types", "@typescript-eslint",
        "@sveltejs", "@capacitor", "@railway", "@sentry", "@prisma", "@biomejs", "@playwright", "@storybook",
        "@salesforce", "@shopify", "@electron", "@modelcontextprotocol", "@openapitools",
    ];
    !jmeno.starts_with('@') || jmeno.split_once('/').is_some_and(|(s, _)| ZNAME.contains(&s))
}

fn pip_klic(jmeno: &str) -> String {
    jmeno.to_lowercase().replace(['_', '.'], "-")
}

/// Balíčky nainstalované z místní složky nebo gitu: pip si k nim ukládá
/// odkud (PEP 610), do výpisu to ale nedává.
fn pip_vlastni(python: Option<&str>) -> HashSet<String> {
    let mut kde = Vec::new();
    if let Some(d) = python.map(std::path::Path::new).and_then(|p| p.parent()) {
        kde.push(d.join(r"Lib\site-packages"));
        kde.extend(d.parent().map(|d| d.join(r"Lib\site-packages")));
    }
    if let Some(r) = std::env::var_os("APPDATA") {
        let r = std::path::Path::new(&r).join("Python");
        kde.extend(std::fs::read_dir(r).into_iter().flatten().flatten().map(|e| e.path().join("site-packages")));
    }
    kde.iter()
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
        .filter(|e| e.path().join("direct_url.json").is_file())
        .filter_map(|e| {
            let j = e.file_name().to_string_lossy().into_owned();
            Some(pip_klic(j.strip_suffix(".dist-info")?.split('-').next()?))
        })
        .collect()
}

fn vyvoj(m: &Maska, a: &Arg) -> Vysledek {
    use crate::devtools::{historie, knihovny, projekty, system};
    use tauri::async_runtime::block_on;
    match a.text("co") {
        Some("nastroje") => {
            let r = block_on(crate::devtools::query_devtools(Some(true)))?;
            let radky = r
                .tools
                .iter()
                .flat_map(|t| t.installs.iter().map(move |i| (t, i)))
                .map(|(t, i)| json!([t.name, vero(&i.version), i.active, i.path_pos, i.source, m.kratka_cesta(&i.path), i.problem.as_deref().map(|p| m.kratka_cesta(p))]))
                .collect();
            Ok(json!({
                "nastroje": tabulka(&["nastroj", "verze", "spusti_terminal", "poradi_v_path", "zdroj", "kde", "problem"], radky),
                "poznamka": "Novější verze zjišťuje jen aplikace na stránce Dev tools.",
            }))
        }
        Some("balicky") => {
            let r = block_on(knihovny::query_dev_libraries(Some(true)))?;
            let spravci: Vec<Value> = r
                .managers
                .iter()
                .map(|s| {
                    let vlastni_pip = if s.kind == "pip" { pip_vlastni(s.path.as_deref()) } else { HashSet::new() };
                    let baliky = s.packages.iter().map(|b| {
                        // Balíček z místní složky nebo gitu je vlastní práce.
                        // Za „spouští:“ jsou už jen jména programů (gitui.exe).
                        let pozn = b.note.as_deref().unwrap_or("").split("spouští:").next().unwrap_or("");
                        let vlastni = !m.je_otevrena() && ((s.kind != "dotnet" && (pozn.contains("git") || pozn.contains("file:") || pozn.contains(['\\', '/'])))
                            || (s.kind == "npm" && !verejny_npm(&b.name))
                            || vlastni_pip.contains(&pip_klic(&b.name)));
                        json!([if vlastni { "(vlastní balíček)" } else { b.name.as_str() }, vero(&b.version)])
                    });
                    json!({ "spravce": s.name, "chyba": s.error, "balicky": baliky.collect::<Vec<_>>() })
                })
                .collect();
            Ok(json!({ "spravci": spravci }))
        }
        Some("knihovny") => {
            let r = block_on(system::query_dev_system_libs(Some(true)))?;
            let radky = r
                .categories
                .iter()
                .flat_map(|k| k.items.iter().map(move |p| (k, p)))
                .map(|(k, p)| json!([k.name, p.name, p.entries.iter().map(|e| json!([e.arch, vero(&e.version), e.note])).collect::<Vec<_>>()]))
                .collect();
            Ok(tabulka(&["skupina", "knihovna", "verze"], radky))
        }
        Some("historie") => {
            let r = historie::prectena()?;
            let radky = r
                .iter()
                .rev()
                .map(|z| {
                    let projekt = !m.je_otevrena() && (z.druh == "command" || z.nazev.to_lowercase().starts_with("projekt"));
                    json!([cas::text(z.ts), z.druh, if projekt { "(projekt)" } else { z.nazev.as_str() }, z.vysledek, z.kod, z.vyznam, z.trvani_ms.map(|t| t / 1000)])
                })
                .collect();
            Ok(omez(&["cas", "druh", "co", "vysledek", "kod", "vyznam", "trvani_s"], radky, 100))
        }
        Some("projekty") => {
            if !m.je_otevrena() {
                return Err(JEN_BEZ_OCHRANY.into());
            }
            let r = block_on(projekty::query_dev_projects(Some(true)))?;
            if let Some(h) = a.text("projekt") {
                let x = r.projects.iter().find(|x| x.name.eq_ignore_ascii_case(h)).ok_or("takový projekt Winsent nezná")?;
                let d = block_on(projekty::query_dev_project(x.id.clone(), Some(true)))?;
                return Ok(json!({
                    "projekt": x.name,
                    "cesta": d.path,
                    "git": d.git.map(|g| json!({ "stav": g.status, "vzdalene": g.remotes, "posledni_commit": g.last_commit })),
                }));
            }
            let radky = r.projects.iter().map(|x| json!([x.name, x.path, x.stacks, x.git])).collect();
            let mut t = omez(&["projekt", "cesta", "druhy", "git"], radky, 200);
            t["neprecteno"] = json!(r.notes);
            Ok(t)
        }
        _ => Err("„co“ musí být nastroje, balicky, knihovny, historie nebo projekty".into()),
    }
}

// ─────────────────────────────── winsent ───────────────────────────────

fn winsent(_: &Maska, _: &Arg) -> Vysledek {
    let z = volej(sluzba::query_collector_health).map_err(chyba)?;
    let mut chyby = Vec::new();
    let s = nebo(volej(sluzba::query_self_usage), &mut chyby, "spotřeba");
    let db = nebo(volej(sluzba::query_db_location), &mut chyby, "databáze");
    let inv = nebo(volej(sluzba::query_inv_status), &mut chyby, "seznam programů");
    Ok(json!({
        "verze": crate::installed_version().map(|v| maska::verze(&v)),
        "protokol": core_types::ipc::PROTOCOL_VERSION,
        "sluzba_bezi_hodin": z1(z.uptime_s as f64 / 3600.0),
        "posledni_vzorek": cas::text(z.last_sample_ts),
        "omezene_sberace": z.degraded,
        "spotreba_sluzby": s.map(|s| json!({ "cpu_pct": z1(s.cpu_pct), "ram_mb": mb(s.ws_bytes) })),
        "databaze": db.map(|d| json!({ "mb": mb(d.bytes), "volno_na_disku_gb": gb(d.free_bytes), "ceka_na_presun": d.pending })),
        "seznam_programu": inv.map(|(b, t)| json!({ "obnovuje_se": b, "naposledy": kdy(Some(t)) })),
        "pawnio": { "nainstalovane": win_sys::pawnio::installed(), "verze": win_sys::pawnio::version().map(|v| maska::verze(&v)) },
        "neprecteno": chyby,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn useky_drzi_prumer_a_spicku() {
        let mut u = Useky::novy(1000, 1100, 10, 2);
        for t in 1000..1020 {
            u.pridej(t, 0, Some(if t == 1005 { 100.0 } else { 0.0 }), 1.0);
        }
        // Oba kraje patří do krajních úseků.
        u.pridej(1100, 1, Some(7.0), 1.0);
        u.pridej(1003, 1, Some(f64::NAN), 1.0);
        let t = u.tabulka(&["a".into(), "b".into()]);
        assert_eq!(t["usek_s"], 10);
        assert_eq!(t["sloupce"].as_array().unwrap().len(), 5);
        let r = t["radky"].as_array().unwrap();
        assert_eq!(r.len(), 3);
        assert_eq!((&r[0][1], &r[0][2], &r[0][3]), (&json!(10.0), &json!(100.0), &Value::Null));
        assert_eq!(r[2][4], json!(7.0));
        // Hodina po sekundách neváží víc než hodina po desítkách sekund.
        let mut u = Useky::novy(0, 7200, 1, 1);
        (0..360).for_each(|i| u.pridej(i * 10, 0, Some(0.0), vaha(7200 - i * 10)));
        (3600..7200).for_each(|t| u.pridej(t, 0, Some(10.0), vaha(7200 - t)));
        let p = u.tabulka(&["a".into()])["radky"][0][1].as_f64().unwrap();
        assert!((p - 5.0).abs() < 0.2, "{p}");
    }

    #[test]
    fn kousky_pokryji_usek_bez_prekryvu() {
        let mut v = Vec::new();
        po_kouscich(0, 3 * DEN, 1, |a, b| {
            v.push((a, b));
            Ok(())
        })
        .unwrap();
        assert_eq!(v.first().unwrap().0, 0);
        assert_eq!(v.last().unwrap().1, 3 * DEN);
        assert!(v.windows(2).all(|w| w[0].1 + 1 == w[1].0));
    }

    #[test]
    fn klid_procesoru_neni_zpomaleni() {
        assert_eq!(zpomaluje(true, Some(3.0)), None);
        assert_eq!(zpomaluje(true, None), None);
        assert_eq!(zpomaluje(true, Some(80.0)), Some(true));
        assert_eq!(zpomaluje(false, Some(80.0)), Some(false));
    }

    #[test]
    fn nezjistene_tpm_neni_vypnute() {
        assert_eq!(tpm(&Some((false, String::new())))["zapnuty"], "nezjištěno");
        assert_eq!(tpm(&Some((true, "2.0".into())))["zapnuty"], true);
        assert_eq!(tpm(&None), Value::Null);
    }

    #[test]
    fn zarizeni_pojmenovana_majitelem() {
        assert_eq!(jmeno_zarizeni("Jana iPhone", "Bluetooth", "Bluetooth", false), "(Bluetooth)");
        assert_eq!(jmeno_zarizeni("AirPods – Jana", "MEDIA", "Zvuk", true), "(Zvuk)");
        assert_eq!(jmeno_zarizeni("NVIDIA RTX", "Display", "Grafika", false), "NVIDIA RTX");
        assert!(bluetooth(r"BTHENUM\{0000}") && !bluetooth(r"USB\VID_1234"));
    }

    #[test]
    fn jmena_podle_vlastni_slozky_nejdou_ven() {
        let (m, o) = (&Maska::default(), &Maska::otevrena());
        assert_eq!(jmeno_app(o, r"path:d:\klienti\rozvod svoboda", "Rozvod Svoboda", None), "Rozvod Svoboda");
        assert_eq!(jmeno_app(m, r"path:d:\klienti\rozvod svoboda", "Rozvod Svoboda", None), VLASTNI);
        assert_eq!(jmeno_app(m, r"path:d:\klienti\rozvod svoboda", "Rozvod Svoboda", Some("tool.exe")), "tool.exe");
        assert_eq!(jmeno_app(m, r"path:c:\program files\neco", "Neco", None), "Neco");
        assert_eq!(jmeno_app(m, "app:hra", "Hra", None), "Hra");
        let z = HashSet::from(["Steam".to_string()]);
        let d = detail(&Some(r#"{"app":"Rozvod","top":[{"name":"Steam"},{"name":"Rozvod"}]}"#.into()), Some(&z));
        assert_eq!(d, json!({"app": VLASTNI, "top": [{"name": "Steam"}, {"name": VLASTNI}]}));
        assert!(zastupce_programu("Arke", r"C:\x\Arke.lnk") && !zastupce_programu("Smlouva", r"C:\x\Smlouva.docx"));
        assert!(!zastupce_programu("Smlouva.docx", r"C:\x\Smlouva.docx.lnk") && !zastupce_programu("Klient", r"C:\x\Klient.bat"));
        assert!(verejny_npm("npm") && verejny_npm("@vue/cli") && !verejny_npm("@firma/nastroj"));
    }

    #[test]
    fn parametry_se_hlidaji() {
        let a = |v: Value| Arg(v.as_object().unwrap().clone());
        assert_eq!(a(json!({"limit": 5})).cislo("limit", 40, 100), 5);
        assert_eq!(a(json!({"limit": 1e9})).cislo("limit", 40, 100), 100);
        assert_eq!(a(json!({"limit": -3})).cislo("limit", 40, 100), 1);
        assert_eq!(a(json!({"limit": "7"})).cislo("limit", 40, 100), 7);
        assert!(a(json!({"od": "blbost"})).usek(DEN, DEN).is_err());
        assert!(a(json!({"od": "2020-01-01"})).usek(DEN, DEN).is_err());
        assert!(a(json!({"od": "2999-01-01"})).usek(DEN, DEN).is_err());
        assert!(a(json!({})).usek(DEN, DEN).is_ok());
    }

    #[test]
    fn popis_nastroju_je_uplny() {
        let mut jmena = HashSet::new();
        for n in NASTROJE {
            assert!(jmena.insert(n.jmeno), "dvakrát {}", n.jmeno);
            assert!(n.jmeno.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'));
            assert!(!n.popis.is_empty() && !n.titul.is_empty());
        }
    }
}
