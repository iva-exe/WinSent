//! Historie akcí Dev tools: co se spustilo, jak to dopadlo a celý výstup.
//!
//! Proč si ji vede UI a ne služba: příkazy běží pod uživatelem v procesu
//! UI a jejich výstup jde jen sem. Auditní záznam služby je o zásazích,
//! které schvaluje ona; tahat přes ni megabajty výpisů winget by jen
//! zvětšovalo její databázi. Stránka Historie oba seznamy spojí podle
//! času.
//!
//! Na disku: `%APPDATA%\Winsent\devtools-historie\` — `index.json`
//! (přehled) a jeden `<id>.txt` na běh. Začátek výpisu se píše průběžně,
//! takže zůstane i po pádu; konec se drží v paměti a dopíše se na závěr.
//! Odpovědi poslané do běžícího příkazu se nezapisují — může to být heslo.
//! Ze samotných příkazů se před zápisem skryjí hesla a tokeny (`tajne`).

use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

#[derive(Clone, Copy)]
struct Limity {
    /// Výstup jednoho běhu; začátek (`hlava`) + konec (zbytek).
    zaznam: usize,
    hlava: usize,
    /// Všechny výpisy dohromady — nejstarší se mažou první.
    celkem: u64,
    /// Kolik záznamů drží přehled (i bez výpisu).
    pocet: usize,
}

const LIMITY: Limity = Limity {
    zaznam: 512 * 1024,
    hlava: 128 * 1024,
    celkem: 20 * 1024 * 1024,
    pocet: 500,
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ZaznamHistorie {
    /// Čas startu v ms (zároveň jméno souboru s výpisem).
    pub id: u64,
    /// Skutečný čas startu v sekundách — stejně jako audit služby. Ne
    /// `id / 1000`: to se při shodě (nebo posunutých hodinách) zvyšuje.
    pub ts: i64,
    /// update | update_all | uninstall | cleanup | command
    pub druh: String,
    /// Nástroj nebo projekt („Git 2.34.1“, „projekt winsent“).
    pub nazev: String,
    /// Kde: cesta instalace nebo projektu.
    pub misto: Option<String>,
    pub prikazy: Vec<String>,
    pub kod: Option<i32>,
    /// bezi | ok | chyba | zastaveno | preruseno | neznamy
    pub vysledek: String,
    /// Co kód znamená, česky.
    pub vyznam: Option<String>,
    pub trvani_ms: Option<u64>,
    /// Několik chybových řádků z výpisu (první a poslední).
    pub chyby: Vec<String>,
    /// Velikost výpisu; 0 = výpis už není (uvolnil místo novějším).
    pub velikost: u64,
    /// Prostředek dlouhého výpisu chybí.
    pub zkraceno: bool,
}

/// Řádek uloženého výpisu pro UI.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct RadekVypisu {
    /// out | err | sys | cmd
    pub stream: &'static str,
    pub line: String,
    pub chyba: bool,
}

/// Co se bude zapisovat (bez výsledku).
#[derive(Debug, Clone, Default)]
pub(super) struct Popis {
    pub druh: &'static str,
    pub nazev: String,
    pub misto: Option<String>,
    pub prikazy: Vec<String>,
}

struct Uloziste {
    dir: PathBuf,
    lim: Limity,
    zaznamy: Vec<ZaznamHistorie>,
    /// Běhy tohohle procesu: jejich soubory rotace nechá být.
    bezi: HashSet<u64>,
}

fn soubor(dir: &Path, id: u64) -> PathBuf {
    dir.join(format!("{id}.txt"))
}

impl Uloziste {
    /// Err = přehled teď nejde přečíst (drží ho antivirus, zálohování…).
    /// Prázdná historie by ho při nejbližším zápisu přepsala a úklid by
    /// smazal všechny výpisy — volající to proto zkusí příště znovu.
    fn otevri(dir: PathBuf, lim: Limity) -> std::io::Result<Self> {
        let index = dir.join("index.json");
        let mut zaznamy: Vec<ZaznamHistorie> = match std::fs::read(&index) {
            Ok(b) => match serde_json::from_slice(&b) {
                Ok(z) => z,
                Err(_) => {
                    // Poškozený přehled odložit, ne přepsat — kdyby ho někdo
                    // chtěl — a z výpisů na disku složit aspoň základ.
                    std::fs::rename(&index, dir.join("index.poskozeny.json"))?;
                    obnov_z_vypisu(&dir)
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e),
        };
        // Starší verze ukládaly příkazy i s hesly; příští zápis je přepíše.
        for p in zaznamy.iter_mut().flat_map(|z| &mut z.prikazy) {
            *p = super::tajne::skryj(p);
        }
        // Co „běží“ z minula, skončilo s WinSentem (job procesy zabil).
        for z in zaznamy.iter_mut().filter(|z| z.vysledek == "bezi") {
            z.vysledek = "preruseno".into();
            z.vyznam = Some("WinSent skončil dřív než příkaz".into());
            z.velikost = std::fs::metadata(soubor(&dir, z.id)).map_or(0, |m| m.len());
        }
        Ok(Uloziste {
            dir,
            lim,
            zaznamy,
            bezi: HashSet::new(),
        })
    }

    /// Přehled přes dočasný soubor a přejmenování: vypnutí uprostřed
    /// zápisu nechá starý, ne půlku nového.
    fn uloz(&self) {
        let _ = std::fs::create_dir_all(&self.dir);
        let Ok(t) = serde_json::to_string(&self.zaznamy) else {
            return;
        };
        let tmp = self.dir.join("index.json.tmp");
        if std::fs::write(&tmp, t).is_ok() {
            let _ = std::fs::rename(&tmp, self.dir.join("index.json"));
        }
    }

    fn zacni(&mut self, p: Popis, ms: u64) -> Zapis {
        // Dva starty v téže milisekundě nesmí sdílet soubor.
        let id = self
            .zaznamy
            .iter()
            .map(|z| z.id + 1)
            .max()
            .unwrap_or(0)
            .max(ms);
        let _ = std::fs::create_dir_all(&self.dir);
        self.zaznamy.push(ZaznamHistorie {
            id,
            ts: (ms / 1000) as i64,
            druh: p.druh.into(),
            nazev: p.nazev,
            misto: p.misto,
            prikazy: p.prikazy.iter().map(|x| super::tajne::skryj(x)).collect(),
            kod: None,
            vysledek: "bezi".into(),
            vyznam: None,
            trvani_ms: None,
            chyby: Vec::new(),
            velikost: 0,
            zkraceno: false,
        });
        self.bezi.insert(id);
        self.uloz();
        Zapis {
            id,
            soubor: File::create(soubor(&self.dir, id)).ok(),
            lim: self.lim,
            zapsano: 0,
            konec: VecDeque::new(),
            konec_bajtu: 0,
            vynechano: 0,
            chyby: Vec::new(),
            start: Instant::now(),
        }
    }

    fn dokonci(&mut self, z: Zapis, d: Dopadlo) {
        let id = z.id;
        let trvani = z.start.elapsed().as_millis() as u64;
        let zkraceno = z.vynechano > 0;
        let chyby = z.chyby.clone();
        z.zavri();
        let velikost = std::fs::metadata(soubor(&self.dir, id)).map_or(0, |m| m.len());
        if let Some(r) = self.zaznamy.iter_mut().find(|r| r.id == id) {
            r.kod = d.kod;
            r.vysledek = d.vysledek.into();
            r.vyznam = d.vyznam;
            r.trvani_ms = Some(trvani);
            r.chyby = chyby;
            r.velikost = velikost;
            r.zkraceno = zkraceno;
        }
        self.bezi.remove(&id);
        self.uklid();
        self.uloz();
    }

    /// Nad strop se maže od nejstaršího: nejdřív výpisy (záznam o akci
    /// zůstane), pak i nejstarší záznamy.
    fn uklid(&mut self) {
        let smaz = |dir: &Path, id| {
            let _ = std::fs::remove_file(soubor(dir, id));
        };
        while self.zaznamy.len() > self.lim.pocet {
            let Some(i) = self.zaznamy.iter().position(|z| !self.bezi.contains(&z.id)) else {
                break;
            };
            smaz(&self.dir, self.zaznamy.remove(i).id);
        }
        let mut celkem: u64 = self.zaznamy.iter().map(|z| z.velikost).sum();
        for z in self.zaznamy.iter_mut() {
            if celkem <= self.lim.celkem {
                break;
            }
            if z.velikost > 0 && !self.bezi.contains(&z.id) {
                smaz(&self.dir, z.id);
                celkem -= z.velikost;
                z.velikost = 0;
            }
        }
        // Výpisy bez záznamu (přehled se poškodil) by nikdo nikdy nesmazal.
        let znama: HashSet<u64> = self.zaznamy.iter().map(|z| z.id).collect();
        for e in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let jm = e.file_name().to_string_lossy().to_string();
            if let Some(id) = jm.strip_suffix(".txt").and_then(|s| s.parse::<u64>().ok()) {
                if !znama.contains(&id) {
                    smaz(&self.dir, id);
                }
            }
        }
    }

    fn vypis(&self, id: u64) -> Result<Vec<RadekVypisu>, String> {
        if !self.zaznamy.iter().any(|z| z.id == id) {
            return Err("Záznam už v historii není".into());
        }
        let b = std::fs::read(soubor(&self.dir, id))
            .map_err(|_| "Výpis už není uložený — uvolnil místo novějším".to_string())?;
        let mut radky: Vec<RadekVypisu> =
            String::from_utf8_lossy(&b).lines().filter_map(cti_radek).collect();
        for r in radky.iter_mut().filter(|r| r.stream == "cmd") {
            r.line = super::tajne::skryj(&r.line);
        }
        Ok(radky)
    }
}

/// Základní záznamy z `<id>.txt`, když se přehled poškodil: čas a příkazy
/// ve výpisech jsou, jen jak běh dopadl se už zjistit nedá.
fn obnov_z_vypisu(dir: &Path) -> Vec<ZaznamHistorie> {
    let mut out: Vec<ZaznamHistorie> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let jm = e.file_name().to_string_lossy().to_string();
            let id = jm.strip_suffix(".txt")?.parse::<u64>().ok()?;
            let b = std::fs::read(e.path()).ok()?;
            let text = String::from_utf8_lossy(&b);
            let radky: Vec<RadekVypisu> = text.lines().filter_map(cti_radek).collect();
            let prikazy: Vec<String> = radky
                .iter()
                .filter(|r| r.stream == "cmd")
                .map(|r| r.line.clone())
                .collect();
            let chyby = radky.iter().filter(|r| r.chyba).take(8);
            Some(ZaznamHistorie {
                id,
                ts: (id / 1000) as i64,
                druh: "command".into(),
                nazev: "Obnovený záznam".into(),
                misto: None,
                kod: None,
                vysledek: "neznamy".into(),
                vyznam: Some("Přehled historie se poškodil — zůstal jen výpis".into()),
                trvani_ms: None,
                chyby: chyby.map(|r| r.line.trim().chars().take(300).collect()).collect(),
                velikost: b.len() as u64,
                zkraceno: false,
                prikazy,
            })
        })
        .collect();
    out.sort_by_key(|z| z.id);
    out
}

/// První znak řádku v souboru: odkud je a jestli je to chyba.
fn znak(stream: &str, chyba: bool) -> char {
    match (stream, chyba) {
        ("err", false) => 'e',
        ("err", true) => 'E',
        ("sys", false) => 's',
        ("sys", true) => 'S',
        ("cmd", _) => 'c',
        (_, false) => 'o',
        (_, true) => 'O',
    }
}

fn cti_radek(r: &str) -> Option<RadekVypisu> {
    let mut z = r.chars();
    let c = z.next()?;
    let stream = match c.to_ascii_lowercase() {
        'o' => "out",
        'e' => "err",
        's' => "sys",
        'c' => "cmd",
        _ => return None,
    };
    Some(RadekVypisu {
        stream,
        line: z.as_str().to_string(),
        chyba: c.is_ascii_uppercase(),
    })
}

/// Jak běh dopadl.
pub(super) struct Dopadlo {
    pub kod: Option<i32>,
    pub vysledek: &'static str,
    pub vyznam: Option<String>,
}

/// Rozepsaný výpis běžícího příkazu.
pub(super) struct Zapis {
    pub id: u64,
    soubor: Option<File>,
    lim: Limity,
    zapsano: usize,
    konec: VecDeque<String>,
    konec_bajtu: usize,
    vynechano: u64,
    chyby: Vec<String>,
    start: Instant,
}

impl Zapis {
    pub fn radek(&mut self, stream: &str, line: &str, chyba: bool) {
        if chyba {
            let s: String = line.trim().chars().take(300).collect();
            // První chyba bývá příčina, poslední následek — oboje.
            if self.chyby.len() >= 8 {
                self.chyby.remove(3);
            }
            self.chyby.push(s);
        }
        let r = if stream == "cmd" {
            format!("{}{}\n", znak(stream, chyba), super::tajne::skryj(line))
        } else {
            format!("{}{line}\n", znak(stream, chyba))
        };
        if self.konec.is_empty() && self.vynechano == 0 && self.zapsano + r.len() <= self.lim.hlava
        {
            self.zapsano += r.len();
            if let Some(f) = self.soubor.as_mut() {
                let _ = f.write_all(r.as_bytes());
            }
            return;
        }
        self.konec_bajtu += r.len();
        self.konec.push_back(r);
        // Rezerva na řádek „vynecháno“, ať soubor strop nepřeleze.
        let strop = self.lim.zaznam.saturating_sub(self.lim.hlava + 100);
        while self.konec_bajtu > strop {
            let Some(x) = self.konec.pop_front() else {
                break;
            };
            self.konec_bajtu -= x.len();
            self.vynechano += 1;
        }
    }

    fn zavri(mut self) {
        let Some(mut f) = self.soubor.take() else {
            return;
        };
        if self.vynechano > 0 {
            let _ = writeln!(f, "s… vynecháno {} řádků …", self.vynechano);
        }
        for r in &self.konec {
            let _ = f.write_all(r.as_bytes());
        }
    }
}

static ULOZISTE: Mutex<Option<Uloziste>> = Mutex::new(None);

/// Přehled historie jen k přečtení, pro můstek (src/mcp). `Uloziste` by
/// poškozený přehled odložilo stranou a běžící příkazy okna označilo za
/// přerušené.
pub fn prectena() -> Result<Vec<ZaznamHistorie>, String> {
    let base = std::env::var_os("APPDATA").ok_or("chybí složka APPDATA")?;
    match std::fs::read(PathBuf::from(base).join(r"Winsent\devtools-historie\index.json")) {
        Ok(b) => serde_json::from_slice(&b).map_err(|_| "Přehled historie je poškozený".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.to_string()),
    }
}

/// Historie uživatele. None v testech (do skutečné historie nepíšou)
/// a bez %APPDATA%.
fn s_ulozistem<R>(f: impl FnOnce(&mut Uloziste) -> R) -> Option<R> {
    if cfg!(test) {
        return None;
    }
    let mut g = ULOZISTE.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        let base = std::env::var_os("APPDATA")?;
        let dir = PathBuf::from(base).join(r"Winsent\devtools-historie");
        // Nejde přečíst: None zůstane a příští dotaz to zkusí znovu.
        *g = Some(Uloziste::otevri(dir, LIMITY).ok()?);
    }
    g.as_mut().map(f)
}

pub(super) fn zacni(p: Popis) -> Option<Zapis> {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    s_ulozistem(|u| u.zacni(p, ms))
}

pub(super) fn dokonci(z: Zapis, d: Dopadlo) {
    s_ulozistem(|u| u.dokonci(z, d));
}

/// Výpis jako text ke stažení: hlavička s tím, co se spustilo a jak to
/// dopadlo, pak výstup bez vnitřních značek (chyby jsou označené).
fn text_ke_stazeni(z: &ZaznamHistorie, radky: &[RadekVypisu]) -> String {
    let mut t = String::from("\u{feff}");
    let mut r = |s: String| {
        t.push_str(&s);
        t.push_str("\r\n");
    };
    r(format!("WinSent — Dev tools: {}", z.nazev));
    r(format!("Čas: {}", cas_utc(z.ts)));
    if let Some(m) = &z.misto {
        r(format!("Kde: {m}"));
    }
    for p in &z.prikazy {
        r(format!("Příkaz: {p}"));
    }
    let kod = z.kod.map(super::vysledek::zapis_kodu);
    r(format!(
        "Výsledek: {}{}{}",
        match z.vysledek.as_str() {
            "ok" => "v pořádku",
            "chyba" => "chyba",
            "zastaveno" => "zastaveno uživatelem",
            "preruseno" => "přerušeno",
            "neznamy" => "neznámý",
            _ => "běží",
        },
        kod.map(|k| format!(", kód {k}")).unwrap_or_default(),
        z.vyznam
            .as_deref()
            .map(|v| format!(" — {v}"))
            .unwrap_or_default()
    ));
    if let Some(ms) = z.trvani_ms {
        r(format!("Trvání: {:.1} s", ms as f64 / 1000.0));
    }
    r("─".repeat(60));
    for x in radky {
        let zac = match (x.stream, x.chyba) {
            ("cmd", _) => "> ",
            ("sys", _) => "# ",
            (_, true) => "! ",
            _ => "  ",
        };
        r(format!("{zac}{}", x.line));
    }
    t
}

/// „2026-12-15 12:30 UTC“ bez závislosti na knihovně (Howard Hinnant,
/// civil_from_days).
fn cas_utc(ts: i64) -> String {
    let (d, s) = (ts.div_euclid(86_400), ts.rem_euclid(86_400));
    let z = d + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let den = doy - (153 * mp + 2) / 5 + 1;
    let mesic = if mp < 10 { mp + 3 } else { mp - 9 };
    let rok = yoe + era * 400 + i64::from(mesic <= 2);
    format!(
        "{rok:04}-{mesic:02}-{den:02} {:02}:{:02} UTC",
        s / 3600,
        s % 3600 / 60
    )
}

/// Jméno souboru ke stažení: jen písmena, čísla a pomlčky.
fn jmeno_souboru(z: &ZaznamHistorie) -> String {
    let mut s = String::new();
    for c in z.nazev.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c);
        } else if !s.ends_with('-') && !s.is_empty() {
            s.push('-');
        }
        if s.len() >= 40 {
            break;
        }
    }
    let s = s.trim_end_matches('-');
    let s = if s.is_empty() { "prikaz" } else { s };
    format!("winsent-{s}-{}.txt", z.id)
}

// ─────────────────────────── Tauri příkazy ───────────────────────────

/// Záznamy od nejnovějšího. Přehled je v paměti — dotaz je levný.
#[tauri::command]
pub async fn query_devtool_history() -> Result<Vec<ZaznamHistorie>, String> {
    crate::v_poolu(|| {
        s_ulozistem(|u| u.zaznamy.iter().rev().cloned().collect()).unwrap_or_default()
    })
    .await
}

/// Uložený výpis jednoho běhu.
#[tauri::command]
pub async fn query_devtool_log(id: u64) -> Result<Vec<RadekVypisu>, String> {
    crate::v_poolu(move || {
        s_ulozistem(|u| u.vypis(id)).unwrap_or_else(|| Err("Historie není dostupná".into()))
    })
    .await?
}

/// „Stáhnout záznam“: uloží výpis jako .txt do Stažených souborů a vrátí
/// cestu. Jméno i složku určuje hostitel, UI posílá jen id.
#[tauri::command]
pub async fn save_devtool_log(id: u64) -> Result<String, String> {
    crate::v_poolu(move || {
        let (jm, text) = s_ulozistem(|u| {
            let radky = u.vypis(id)?;
            let z = u
                .zaznamy
                .iter()
                .find(|z| z.id == id)
                .ok_or("Záznam už v historii není")?;
            Ok::<_, String>((jmeno_souboru(z), text_ke_stazeni(z, &radky)))
        })
        .ok_or("Historie není dostupná")??;
        crate::save_report_blok(jm, text)
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slozka(jm: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ws-historie-{jm}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }
    fn popis(n: &str) -> Popis {
        Popis {
            druh: "update",
            nazev: n.into(),
            misto: None,
            prikazy: vec!["winget upgrade".into()],
        }
    }
    fn ok() -> Dopadlo {
        Dopadlo {
            kod: Some(0),
            vysledek: "ok",
            vyznam: None,
        }
    }

    #[test]
    fn vypis_prezije_a_drzi_chyby() {
        let d = slozka("a");
        let mut u = Uloziste::otevri(d.clone(), LIMITY).unwrap();
        let mut z = u.zacni(popis("Git 2.34.1"), 1_000_000);
        z.radek("cmd", "winget upgrade", false);
        z.radek("out", "Stahuji", false);
        z.radek("out", "Installer failed with exit code: 1", true);
        z.radek("err", "", false);
        let id = z.id;
        u.dokonci(
            z,
            Dopadlo {
                kod: Some(-1_978_335_226),
                vysledek: "chyba",
                vyznam: Some("instalátor selhal".into()),
            },
        );
        // Znovu otevřené (další spuštění WinSentu).
        let u = Uloziste::otevri(d.clone(), LIMITY).unwrap();
        let r = &u.zaznamy[0];
        assert_eq!(r.chyby, ["Installer failed with exit code: 1"]);
        assert!(r.velikost > 0 && !r.zkraceno);
        let v = u.vypis(id).unwrap();
        assert_eq!(v.len(), 4);
        assert_eq!((v[0].stream, v[2].chyba), ("cmd", true));
        assert_eq!((v[3].stream, v[3].line.as_str()), ("err", ""));
        assert!(u.vypis(5).is_err(), "cizí id");
        let t = text_ke_stazeni(r, &v);
        assert!(t.contains("! Installer failed") && t.contains("0x8A150006"), "{t}");
        assert_eq!(jmeno_souboru(r), format!("winsent-git-2-34-1-{id}.txt"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn tajne_hodnoty_se_na_disk_nedostanou() {
        let d = slozka("e");
        let mut u = Uloziste::otevri(d.clone(), LIMITY).unwrap();
        let prikaz = "npm publish --token Tajne123 --tag beta";
        let mut p = popis("x");
        p.prikazy = vec![prikaz.into()];
        let mut z = u.zacni(p, 1);
        z.radek("cmd", prikaz, false);
        let id = z.id;
        u.dokonci(z, ok());
        assert_eq!(u.zaznamy[0].prikazy, ["npm publish --token <skryto> --tag beta"]);
        for s in [d.join("index.json"), soubor(&d, id)] {
            let t = std::fs::read_to_string(&s).unwrap();
            assert!(!t.contains("Tajne123") && t.contains("--tag beta"), "{t}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn dlouhy_vypis_drzi_zacatek_i_konec() {
        let d = slozka("b");
        let lim = Limity {
            zaznam: 4000,
            hlava: 1000,
            ..LIMITY
        };
        let mut u = Uloziste::otevri(d.clone(), lim).unwrap();
        let mut z = u.zacni(popis("x"), 1);
        for i in 0..2000 {
            z.radek("out", &format!("radek {i}"), false);
        }
        let id = z.id;
        u.dokonci(z, ok());
        assert!(u.zaznamy[0].zkraceno);
        assert!(u.zaznamy[0].velikost <= 4000, "{}", u.zaznamy[0].velikost);
        let v = u.vypis(id).unwrap();
        assert_eq!(v[0].line, "radek 0");
        assert_eq!(v.last().unwrap().line, "radek 1999");
        assert!(v.iter().any(|r| r.stream == "sys" && r.line.contains("vynecháno")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn rotace_maze_nejstarsi() {
        let d = slozka("c");
        let lim = Limity {
            celkem: 2500,
            pocet: 4,
            ..LIMITY
        };
        let mut u = Uloziste::otevri(d.clone(), lim).unwrap();
        // Dlouhý běh, který pořád píše, rotace nechá být.
        let bezici = u.zacni(popis("bezi"), 1);
        let mut ids = Vec::new();
        for _ in 0..5 {
            let mut z = u.zacni(popis("x"), 1);
            z.radek("out", &"a".repeat(990), false);
            ids.push(z.id);
            u.dokonci(z, ok());
        }
        assert_eq!(ids.iter().collect::<HashSet<_>>().len(), 5, "id se neopakují");
        assert_eq!(u.zaznamy.len(), 4);
        assert!(u.zaznamy.iter().any(|z| z.id == bezici.id));
        assert!(u.zaznamy.iter().map(|z| z.velikost).sum::<u64>() <= 2500);
        assert!(u.vypis(ids[4]).is_ok(), "nejnovější zůstává");
        assert!(!soubor(&d, ids[0]).exists());
        // Záznam bez výpisu to řekne.
        let bez = u.zaznamy.iter().find(|z| z.velikost == 0 && z.id != bezici.id);
        assert!(u.vypis(bez.unwrap().id).unwrap_err().contains("uvolnil"));
        drop(bezici);
        // Shodný čas startu posune id, ne zobrazený čas.
        assert!(u.zaznamy.iter().all(|z| z.ts == 0));
        // Po novém startu je rozběhnutý záznam přerušený.
        let u = Uloziste::otevri(d.clone(), lim).unwrap();
        assert!(u.zaznamy.iter().any(|z| z.vysledek == "preruseno"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn poskozeny_prehled_neshodi_historii() {
        let d = slozka("d");
        std::fs::create_dir_all(&d).unwrap();
        // Poškozený i neplatným UTF-8; výpis z minula na disku zůstal.
        std::fs::write(d.join("index.json"), b"{p\xF9lka").unwrap();
        std::fs::write(d.join("5000.txt"), "cwinget upgrade\nOfatal: x\n").unwrap();
        let mut u = Uloziste::otevri(d.clone(), LIMITY).unwrap();
        assert!(d.join("index.poskozeny.json").exists());
        assert_eq!(u.zaznamy.len(), 1);
        let z = &u.zaznamy[0];
        assert_eq!((z.id, z.ts, z.vysledek.as_str()), (5000, 5, "neznamy"));
        assert_eq!((z.prikazy[0].as_str(), z.chyby[0].as_str()), ("winget upgrade", "fatal: x"));
        // Další běh obnovený výpis nesmaže.
        let z = u.zacni(popis("x"), 9000);
        u.dokonci(z, ok());
        assert_eq!(u.vypis(5000).unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&d);
        // Přehled, který jen teď nejde přečíst (tady je to složka), není
        // prázdná historie.
        std::fs::create_dir_all(d.join("index.json")).unwrap();
        assert!(Uloziste::otevri(d.clone(), LIMITY).is_err());
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(cas_utc(0), "1970-01-01 00:00 UTC");
        assert_eq!(cas_utc(1_765_801_800), "2025-12-15 12:30 UTC");
    }
}
