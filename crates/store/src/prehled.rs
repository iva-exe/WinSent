//! Přehled po deseti sekundách: provoz sítě per aplikace a protějšek
//! a aplikace, která systém v tu chvíli nejvíc zatěžovala.
//!
//! Ukládají se jen součty („kam a kolik", nikdy co) a jen na den —
//! slouží časovým osám v Tasks, Network a Programs. Grafy zátěže jedné
//! aplikace nic nového neukládají, skládají se ze vzorků procesů.

use std::collections::{BTreeMap, HashMap};

use core_types::proc::{AppPoint, NetAppDen};
use rusqlite::{params, Connection, OptionalExtension};

/// Délka jednoho kbelíku.
pub const KROK_S: i64 = 10;
/// Jak dlouho se přehled drží: den a hodina rezervy na okraj osy.
pub const DRZET_S: i64 = 25 * 3600;

/// Provoz jedné aplikace s jedním protějškem v kbelíku.
#[derive(Debug, Clone, PartialEq)]
pub struct Cil {
    /// Adresa; prázdná = „ostatní" (protějšky nad strop řádků).
    pub adresa: String,
    /// 0 = náhodný port klienta, nic neříká.
    pub port: u16,
    pub rx: u64,
    pub tx: u64,
}

/// Provoz jedné aplikace v kbelíku.
#[derive(Debug, Clone, PartialEq)]
pub struct SitAplikace {
    pub identity_key: String,
    pub app_name: String,
    pub publisher: Option<String>,
    pub cile: Vec<Cil>,
}

/// Druhy zátěže, pro které se nejnáročnější aplikace sleduje. Čísla
/// jsou v databázi i v protokolu, neměnit.
pub const SYS: u8 = 0;
pub const CPU: u8 = 1;
pub const RAM: u8 = 2;
pub const GPU: u8 = 3;
pub const DISK: u8 = 4;
pub const SIT: u8 = 5;

/// Hodnota druhu je v procentech; disk a síť jsou v bajtech za sekundu.
fn procenta(druh: u8) -> bool {
    druh <= GPU
}

/// Nejnáročnější aplikace kbelíku a její průměrná zátěž.
#[derive(Debug, Clone, PartialEq)]
pub struct Top {
    pub identity_key: String,
    pub app_name: String,
    pub publisher: Option<String>,
    pub hodnota: f64,
}

/// Nejmenší zátěž, která za zmínku stojí. Pod ní je odpověď „nikdo":
/// vybírat vítěze mezi nulami by na osu psalo náhodná jména.
pub fn stoji_za_rec(druh: u8, hodnota: f64) -> bool {
    hodnota >= if procenta(druh) { 0.1 } else { 1024.0 }
}

/// Jeden hotový kbelík, jak ho posílá sampler.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Kbelik {
    /// Začátek, zarovnaný na [`KROK_S`].
    pub ts: i64,
    pub sit: Vec<SitAplikace>,
    /// Druh zátěže a kdo v něm vedl; None = měřilo se, ale nikdo.
    pub top: Vec<(u8, Option<Top>)>,
    /// Teploty disků (index, °C). Posílá je vlastní vlákno samostatným
    /// kbelíkem — čtení SMART nesmí zdržet sampler.
    pub disky: Vec<(u32, i32)>,
}

fn app_id(
    conn: &Connection,
    key: &str,
    name: &str,
    publisher: Option<&str>,
) -> Result<i64, rusqlite::Error> {
    // Aktualizace jen při změně: bez WHERE by se řádek přepsal pokaždé.
    conn.prepare_cached(
        "INSERT INTO prov_app (identity_key, app_name, publisher) VALUES (?1, ?2, ?3)
         ON CONFLICT (identity_key) DO UPDATE
            SET app_name = excluded.app_name,
                publisher = COALESCE(excluded.publisher, publisher)
            WHERE app_name <> excluded.app_name
               OR (excluded.publisher IS NOT NULL AND publisher IS NOT excluded.publisher)",
    )?
    .execute(params![key, name, publisher])?;
    conn.prepare_cached("SELECT id FROM prov_app WHERE identity_key = ?1")?
        .query_row(params![key], |r| r.get(0))
}

fn cil_id(conn: &Connection, adresa: &str) -> Result<i64, rusqlite::Error> {
    if adresa.is_empty() {
        return Ok(0);
    }
    let znamy: Option<i64> = conn
        .prepare_cached("SELECT id FROM prov_cil WHERE adresa = ?1")?
        .query_row(params![adresa], |r| r.get(0))
        .optional()?;
    if let Some(id) = znamy {
        return Ok(id);
    }
    conn.prepare_cached("INSERT INTO prov_cil (adresa) VALUES (?1)")?
        .execute(params![adresa])?;
    Ok(conn.last_insert_rowid())
}

/// Zapíše kbelíky. Transakci drží volající (dávka vzorků). Tentýž kbelík
/// podruhé (restart služby uprostřed) se přičte, nepřepíše.
pub fn zapis_in(tx: &Connection, kbeliky: &[Kbelik]) -> Result<(), rusqlite::Error> {
    for k in kbeliky {
        for a in &k.sit {
            let app = app_id(tx, &a.identity_key, &a.app_name, a.publisher.as_deref())?;
            for c in &a.cile {
                let cil = cil_id(tx, &c.adresa)?;
                tx.prepare_cached(
                    "INSERT INTO sit_10s (ts, app_id, cil_id, port, rx, tx)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT (ts, app_id, cil_id, port) DO UPDATE
                        SET rx = rx + excluded.rx, tx = tx + excluded.tx",
                )?
                .execute(params![
                    k.ts,
                    app,
                    cil,
                    c.port as i64,
                    c.rx as i64,
                    c.tx as i64
                ])?;
            }
        }
        for (druh, t) in &k.top {
            let (app, hodnota) = match t {
                Some(t) => (
                    app_id(tx, &t.identity_key, &t.app_name, t.publisher.as_deref())?,
                    t.hodnota * if procenta(*druh) { 10.0 } else { 1.0 },
                ),
                None => (0, 0.0),
            };
            tx.prepare_cached(
                "INSERT OR REPLACE INTO top_druh_10s (ts, druh, app_id, hodnota)
                 VALUES (?1, ?2, ?3, ?4)",
            )?
            .execute(params![k.ts, *druh as i64, app, hodnota as i64])?;
        }
        for (disk, c) in &k.disky {
            tx.prepare_cached("INSERT OR REPLACE INTO teplota_disku (ts, disk, c) VALUES (?1, ?2, ?3)")?
                .execute(params![k.ts, disk, c])?;
        }
    }
    Ok(())
}

/// Body teploty v čase: (ts, °C).
pub type Teploty = Vec<(i64, f32)>;

/// Teploty po 10 s: procesor, grafika a disky podle indexu. Co čidlo
/// nehlásilo, to v řadě chybí. Čte jen dva spodní stupně kaskády, tedy
/// týden zpátky.
#[allow(clippy::type_complexity)]
pub fn teploty(
    conn: &Connection,
    from: i64,
    to: i64,
) -> Result<(Teploty, Teploty, Vec<(u32, Teploty)>), rusqlite::Error> {
    let (mut cpu, mut gpu) = (Vec::new(), Vec::new());
    let mut stmt = conn.prepare_cached(
        "SELECT ts, cpu_temp_c, gpu_temp_c FROM system_10s WHERE ts BETWEEN ?1 AND ?2
         UNION ALL
         SELECT (ts/10)*10, AVG(cpu_temp_c), AVG(gpu_temp_c) FROM system_1s
         WHERE ts BETWEEN ?1 AND ?2 GROUP BY ts/10
         ORDER BY 1",
    )?;
    let mut rows = stmt.query(params![from, to])?;
    while let Some(r) = rows.next()? {
        let ts = r.get(0)?;
        if let Some(c) = r.get::<_, Option<f64>>(1)? {
            cpu.push((ts, c as f32));
        }
        if let Some(c) = r.get::<_, Option<f64>>(2)? {
            gpu.push((ts, c as f32));
        }
    }
    let mut disky: BTreeMap<u32, Teploty> = BTreeMap::new();
    let mut stmt = conn.prepare_cached(
        "SELECT ts, disk, c FROM teplota_disku WHERE ts BETWEEN ?1 AND ?2 ORDER BY ts",
    )?;
    let mut rows = stmt.query(params![from, to])?;
    while let Some(r) = rows.next()? {
        disky
            .entry(r.get(1)?)
            .or_default()
            .push((r.get(0)?, r.get::<_, i64>(2)? as f32));
    }
    Ok((cpu, gpu, disky.into_iter().collect()))
}

/// Totéž ve vlastní transakci.
pub fn zapis(conn: &mut Connection, kbeliky: &[Kbelik]) -> Result<(), rusqlite::Error> {
    let tx = conn.transaction()?;
    zapis_in(&tx, kbeliky)?;
    tx.commit()
}

/// Je přehled nejnáročnějších aplikací prázdný (první start po
/// aktualizaci)? Rozhoduje CPU: SYS a síť přenesla už migrace.
pub fn top_prazdny(conn: &Connection) -> bool {
    conn.query_row(
        "SELECT NOT EXISTS (SELECT 1 FROM top_druh_10s WHERE druh = 1)",
        [],
        |r| r.get(0),
    )
    .unwrap_or(false)
}

/// Odkdy se provoz aplikací zapisuje. Starší úsek osy je „neměřeno",
/// ne „nic se nestahovalo".
pub fn sit_od(conn: &Connection) -> i64 {
    conn.query_row("SELECT value FROM meta WHERE key = 'sit_od'", [], |r| {
        r.get::<_, String>(0)
    })
    .ok()
    .and_then(|v| v.parse().ok())
    .unwrap_or(0)
}

/// Nejnáročnější aplikace v čase: `(aplikace, body)`, kde aplikace je
/// `(identity_key, jméno)` a bod `(ts, index aplikace, hodnota)`.
/// Prázdný identity_key = v tu chvíli nikdo.
#[allow(clippy::type_complexity)]
pub fn top_historie(
    conn: &Connection,
    druh: u8,
    from: i64,
    to: i64,
) -> Result<(Vec<(String, String)>, Vec<(i64, u32, f32)>), rusqlite::Error> {
    let mut stmt = conn.prepare_cached(
        "SELECT t.ts, t.app_id, t.hodnota, COALESCE(a.identity_key, ''), COALESCE(a.app_name, '')
         FROM top_druh_10s t LEFT JOIN prov_app a ON a.id = t.app_id
         WHERE t.ts BETWEEN ?1 AND ?2 AND t.druh = ?3 ORDER BY t.ts",
    )?;
    let mut aplikace = Vec::new();
    let mut index: HashMap<i64, u32> = HashMap::new();
    let mut body = Vec::new();
    let delitel = if procenta(druh) { 10.0 } else { 1.0 };
    let mut rows = stmt.query(params![from, to, druh as i64])?;
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(1)?;
        let i = match index.get(&id) {
            Some(i) => *i,
            None => {
                aplikace.push((r.get(3)?, r.get(4)?));
                let i = (aplikace.len() - 1) as u32;
                index.insert(id, i);
                i
            }
        };
        body.push((r.get(0)?, i, r.get::<_, i64>(2)? as f32 / delitel));
    }
    Ok((aplikace, body))
}

/// Provoz aplikace po kbelících: `(ts, přijato, odesláno)` v bajtech.
/// Kbelíky bez provozu chybí.
pub fn sit_historie(
    conn: &Connection,
    key: &str,
    from: i64,
    to: i64,
) -> Result<Vec<(i64, u64, u64)>, rusqlite::Error> {
    let mut stmt = conn.prepare_cached(
        "SELECT ts, SUM(rx), SUM(tx) FROM sit_10s
         WHERE ts BETWEEN ?2 AND ?3
           AND app_id = (SELECT id FROM prov_app WHERE identity_key = ?1)
         GROUP BY ts ORDER BY ts",
    )?;
    let rows = stmt.query_map(params![key, from, to], |r| {
        Ok((
            r.get(0)?,
            r.get::<_, i64>(1)?.max(0) as u64,
            r.get::<_, i64>(2)?.max(0) as u64,
        ))
    })?;
    rows.collect()
}

/// S kým aplikace v úseku mluvila, největší objem první.
pub fn sit_cile(
    conn: &Connection,
    key: &str,
    from: i64,
    to: i64,
) -> Result<Vec<Cil>, rusqlite::Error> {
    let mut stmt = conn.prepare_cached(
        "SELECT COALESCE(c.adresa, ''), s.port, SUM(s.rx), SUM(s.tx)
         FROM sit_10s s LEFT JOIN prov_cil c ON c.id = s.cil_id
         WHERE s.ts BETWEEN ?2 AND ?3
           AND s.app_id = (SELECT id FROM prov_app WHERE identity_key = ?1)
         GROUP BY s.cil_id, s.port ORDER BY SUM(s.rx + s.tx) DESC",
    )?;
    let rows = stmt.query_map(params![key, from, to], |r| {
        Ok(Cil {
            adresa: r.get(0)?,
            port: r.get::<_, i64>(1)? as u16,
            rx: r.get::<_, i64>(2)?.max(0) as u64,
            tx: r.get::<_, i64>(3)?.max(0) as u64,
        })
    })?;
    rows.collect()
}

/// Všechny dvojice aplikace–protějšek od `from` a kdy spolu mluvily
/// naposledy (nedávná místa na mapě). Největší objem první.
pub fn sit_mista(
    conn: &Connection,
    from: i64,
    strop: u32,
) -> Result<Vec<(String, Cil, i64)>, rusqlite::Error> {
    let mut stmt = conn.prepare_cached(
        "SELECT a.identity_key, c.adresa, s.port, s.rx, s.tx, s.last_ts
         FROM (SELECT app_id, cil_id, MAX(port) port, SUM(rx) rx, SUM(tx) tx, MAX(ts) last_ts
               FROM sit_10s WHERE ts >= ?1 AND cil_id > 0 GROUP BY app_id, cil_id
               ORDER BY SUM(rx + tx) DESC LIMIT ?2) s
         JOIN prov_app a ON a.id = s.app_id
         JOIN prov_cil c ON c.id = s.cil_id
         ORDER BY s.rx + s.tx DESC",
    )?;
    let rows = stmt.query_map(params![from, strop], |r| {
        Ok((
            r.get(0)?,
            Cil {
                adresa: r.get(1)?,
                port: r.get::<_, i64>(2)? as u16,
                rx: r.get::<_, i64>(3)?.max(0) as u64,
                tx: r.get::<_, i64>(4)?.max(0) as u64,
            },
            r.get(5)?,
        ))
    })?;
    rows.collect()
}

/// Aplikace, které v úseku něco stáhly nebo odeslaly.
pub fn sit_aplikace(
    conn: &Connection,
    from: i64,
    to: i64,
) -> Result<Vec<NetAppDen>, rusqlite::Error> {
    let mut stmt = conn.prepare_cached(
        "SELECT a.identity_key, a.app_name, a.publisher, s.rx, s.tx, s.last_ts
         FROM (SELECT app_id, SUM(rx) rx, SUM(tx) tx, MAX(ts) last_ts
               FROM sit_10s WHERE ts BETWEEN ?1 AND ?2 GROUP BY app_id) s
         JOIN prov_app a ON a.id = s.app_id
         ORDER BY s.rx + s.tx DESC",
    )?;
    let rows = stmt.query_map(params![from, to], |r| {
        Ok(NetAppDen {
            identity_key: r.get(0)?,
            app_name: r.get(1)?,
            publisher: r.get(2)?,
            rx: r.get::<_, i64>(3)?.max(0) as u64,
            tx: r.get::<_, i64>(4)?.max(0) as u64,
            last_ts: r.get(5)?,
        })
    })?;
    rows.collect()
}

/// Provoz s danými adresami: body po kbelících a aplikace, které s nimi
/// mluvily.
#[allow(clippy::type_complexity)]
pub fn sit_adresy(
    conn: &Connection,
    adresy: &[std::net::IpAddr],
    from: i64,
    to: i64,
) -> Result<(Vec<(i64, u64, u64)>, Vec<NetAppDen>), rusqlite::Error> {
    // Adresa se vypisuje z IpAddr, takže v JSON není co escapovat.
    let seznam = format!("[{}]", adresy.iter().map(|a| format!("\"{a}\"")).collect::<Vec<_>>().join(","));
    let mut stmt = conn.prepare_cached(
        "SELECT s.ts, a.identity_key, a.app_name, a.publisher, SUM(s.rx), SUM(s.tx)
         FROM sit_10s s JOIN prov_app a ON a.id = s.app_id
         WHERE s.ts BETWEEN ?2 AND ?3
           AND s.cil_id IN (SELECT id FROM prov_cil WHERE adresa IN (SELECT value FROM json_each(?1)))
         GROUP BY s.ts, s.app_id ORDER BY s.ts",
    )?;
    let mut body: Vec<(i64, u64, u64)> = Vec::new();
    let mut apps: Vec<NetAppDen> = Vec::new();
    let mut rows = stmt.query(params![seznam, from, to])?;
    while let Some(r) = rows.next()? {
        let ts: i64 = r.get(0)?;
        let key: String = r.get(1)?;
        let (rx, tx) = (r.get::<_, i64>(4)?.max(0) as u64, r.get::<_, i64>(5)?.max(0) as u64);
        match body.last_mut() {
            Some(b) if b.0 == ts => {
                b.1 += rx;
                b.2 += tx;
            }
            _ => body.push((ts, rx, tx)),
        }
        match apps.iter_mut().find(|a| a.identity_key == key) {
            Some(a) => {
                a.rx += rx;
                a.tx += tx;
                a.last_ts = ts;
            }
            None => apps.push(NetAppDen {
                identity_key: key,
                app_name: r.get(2)?,
                publisher: r.get(3)?,
                rx,
                tx,
                last_ts: ts,
            }),
        }
    }
    Ok((body, apps))
}

/// Identity, které od `from` běžely, a kdy naposledy.
pub fn nedavne(conn: &Connection, from: i64) -> Result<Vec<(String, i64)>, rusqlite::Error> {
    let mut stmt = conn.prepare_cached(
        "SELECT identity_key, MAX(last_ts) FROM proc_names_v
         WHERE last_ts >= ?1 AND identity_key IS NOT NULL AND identity_key <> ''
         GROUP BY identity_key",
    )?;
    let rows = stmt.query_map(params![from], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect()
}

/// Zátěž jedné aplikace v čase — součet přes její procesy.
///
/// Vzorky mají klíč (čas, pid), takže se nečtou celé: jde se po časech
/// systémové tabulky a v každém se sáhne jen na pidy aplikace. Pid platí
/// jen od vzniku instance do vzniku další instance téhož pidu, jinak by
/// recyklovaný pid přičetl cizí proces.
pub fn aplikace_historie(
    conn: &Connection,
    key: &str,
    from: i64,
    to: i64,
) -> Result<Vec<AppPoint>, rusqlite::Error> {
    // Řádek instance se obnovuje jednou za pět minut, proces tedy žil
    // i chvíli po svém last_ts.
    const DOZNIVANI_S: i64 = 330;
    let instance: Vec<(i64, i64, i64)> = conn
        .prepare_cached(
            "SELECT pid, first_ts,
                    MIN(last_ts + ?4,
                        COALESCE((SELECT MIN(d.first_ts) - 1 FROM proc_names_v d
                                  WHERE d.pid = v.pid AND d.first_ts > v.first_ts),
                                 last_ts + ?4))
             FROM proc_names_v v
             WHERE last_ts >= ?2 - ?4 AND first_ts <= ?3 AND identity_key = ?1",
        )?
        .query_map(params![key, from, to, DOZNIVANI_S], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<Result<_, _>>()?;

    // cpu ‰, ws kB, gpu ‰ (None = neměřilo se), čtení, zápis.
    let mut body: BTreeMap<i64, (i64, i64, Option<i64>, i64, i64)> = BTreeMap::new();
    for (sys, vzorky, span) in [
        ("system_1s", "sample_1s", 0),
        ("system_10s", "sample_10s", 9),
        ("system_1m", "sample_1m", 59),
    ] {
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT s.ts, s.cpu_pm, s.ws_kb, s.gpu_pm, s.io_r, s.io_w
             FROM {sys} t CROSS JOIN {vzorky} s ON s.ts = t.ts AND s.proc_id = ?1
             WHERE t.ts BETWEEN ?2 AND ?3"
        ))?;
        for &(pid, prvni, posledni) in &instance {
            // Agregát má ts = začátek kbelíku, proto rezerva o jeho délku.
            let (a, b) = (from.max(prvni - span), to.min(posledni));
            if a > b {
                continue;
            }
            let mut rows = stmt.query(params![pid, a, b])?;
            while let Some(r) = rows.next()? {
                let c = |i: usize| r.get::<_, Option<i64>>(i).map(|v| v.unwrap_or(0));
                let e = body.entry(r.get(0)?).or_insert((0, 0, None, 0, 0));
                e.0 += c(1)?;
                e.1 += c(2)?;
                if let Some(g) = r.get::<_, Option<i64>>(3)? {
                    e.2 = Some(e.2.unwrap_or(0) + g);
                }
                e.3 += c(4)?;
                e.4 += c(5)?;
            }
        }
    }
    Ok(body
        .into_iter()
        .map(|(ts, (cpu, ws, gpu, r, w))| AppPoint {
            ts,
            cpu_pct: cpu as f32 / 10.0,
            ws_bytes: ws.max(0) as u64 * 1024,
            gpu_pct: gpu.map(|g| g as f32 / 10.0),
            disk_r_bps: r.max(0) as u64,
            disk_w_bps: w.max(0) as u64,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        crate::migrations::run(&c).unwrap();
        c
    }

    fn cil(adresa: &str, rx: u64, tx: u64) -> Cil {
        Cil {
            adresa: adresa.into(),
            port: 443,
            rx,
            tx,
        }
    }

    fn kbelik(ts: i64, key: &str, cile: Vec<Cil>) -> Kbelik {
        Kbelik {
            ts,
            sit: vec![SitAplikace {
                identity_key: key.into(),
                app_name: key.to_uppercase(),
                publisher: None,
                cile,
            }],
            top: vec![
                (
                    CPU,
                    Some(Top {
                        identity_key: key.into(),
                        app_name: key.to_uppercase(),
                        publisher: None,
                        hodnota: 12.5,
                    }),
                ),
                (DISK, None),
            ],
            disky: Vec::new(),
        }
    }

    #[test]
    fn teploty_z_obou_stupnu_a_disku() {
        let mut c = db();
        c.execute_batch(
            "INSERT INTO system_10s (ts, cpu_pct, mem_used_mb, cpu_temp_c, gpu_temp_c)
                VALUES (100, 1, 1, 50, NULL);
             INSERT INTO system_1s (ts, cpu_pct, mem_used_mb, cpu_temp_c, gpu_temp_c) VALUES
                (110, 1, 1, 40, 60), (111, 1, 1, 60, NULL), (120, 1, 1, NULL, 70);",
        )
        .unwrap();
        let disk = |ts, disky| Kbelik { ts, disky, ..Kbelik::default() };
        zapis(&mut c, &[disk(100, vec![(0, 41), (2, 35)]), disk(130, vec![(0, 42)])]).unwrap();
        let (cpu, gpu, disky) = teploty(&c, 100, 200).unwrap();
        assert_eq!(cpu, vec![(100, 50.0), (110, 50.0)]);
        assert_eq!(gpu, vec![(110, 60.0), (120, 70.0)]);
        assert_eq!(
            disky,
            vec![(0, vec![(100, 41.0), (130, 42.0)]), (2, vec![(100, 35.0)])]
        );
        // Staré teploty disků odchází s přehledem.
        crate::retention::tick(&c).unwrap();
        assert!(teploty(&c, 0, 200).unwrap().2.is_empty());
    }

    #[test]
    fn zapis_a_cteni_provozu() {
        let mut c = db();
        zapis(
            &mut c,
            &[
                kbelik(1000, "a", vec![cil("1.1.1.1", 100, 10), cil("", 5, 5)]),
                kbelik(1010, "a", vec![cil("1.1.1.1", 50, 0)]),
                kbelik(1010, "b", vec![cil("2.2.2.2", 7, 0)]),
            ],
        )
        .unwrap();
        // Restart uprostřed kbelíku: přičte se.
        zapis(&mut c, &[kbelik(1010, "a", vec![cil("1.1.1.1", 1, 1)])]).unwrap();
        assert_eq!(
            sit_historie(&c, "a", 0, 2000).unwrap(),
            vec![(1000, 105, 15), (1010, 51, 1)]
        );
        let cile = sit_cile(&c, "a", 1000, 1000).unwrap();
        assert_eq!(cile.len(), 2);
        assert_eq!(cile[0], cil("1.1.1.1", 100, 10));
        assert_eq!(cile[1].adresa, "", "nad strop = ostatní");
        let apps = sit_aplikace(&c, 1005, 2000).unwrap();
        assert_eq!(apps.len(), 2);
        assert_eq!((apps[0].identity_key.as_str(), apps[0].rx), ("a", 51));
        assert!(sit_historie(&c, "neznama", 0, 2000).unwrap().is_empty());

        let (body, apps) = sit_adresy(&c, &["1.1.1.1".parse().unwrap()], 0, 2000).unwrap();
        assert_eq!(body, vec![(1000, 100, 10), (1010, 51, 1)]);
        assert_eq!((apps.len(), apps[0].rx, apps[0].last_ts), (1, 151, 1010));
        assert!(sit_adresy(&c, &[], 0, 2000).unwrap().0.is_empty());

        let mista = sit_mista(&c, 0, 10).unwrap();
        assert_eq!(mista.len(), 2, "ostatní místo nemají");
        assert_eq!(
            (mista[0].0.as_str(), mista[0].1.rx, mista[0].2),
            ("a", 151, 1010)
        );

        // Druhy se nemíchají a „nikdo" je v odpovědi vidět.
        let (apps, body) = top_historie(&c, DISK, 0, 2000).unwrap();
        assert_eq!((body.len(), apps[0].0.as_str()), (2, ""));
        assert!(top_historie(&c, GPU, 0, 2000).unwrap().1.is_empty());
        let (apps, body) = top_historie(&c, CPU, 0, 2000).unwrap();
        assert_eq!(body.len(), 2);
        assert_eq!(apps[body[0].1 as usize].0, "a");
        assert!((body[0].2 - 12.5).abs() < 0.01);
        assert!(!top_prazdny(&c));
        assert!(sit_od(&c) > 0);
    }

    #[test]
    fn retence_smaze_stary_provoz() {
        let mut c = db();
        zapis(&mut c, &[kbelik(1000, "a", vec![cil("1.1.1.1", 1, 1)])]).unwrap();
        crate::retention::tick(&c).unwrap();
        for t in ["sit_10s", "top_druh_10s"] {
            let n: i64 = c
                .query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0))
                .unwrap();
            assert_eq!(n, 0, "{t}");
        }
    }

    // Součet přes procesy aplikace; recyklovaný pid cizí zátěž nepřičte.
    #[test]
    fn historie_aplikace_scita_jen_svoje() {
        let c = db();
        c.execute_batch(
            "INSERT INTO proc_names_v (pid, first_ts, name, last_ts, identity_key) VALUES
                (1, 900, 'a.exe', 1100, 'a'), (2, 900, 'a.exe', 1000, 'a'),
                (2, 1005, 'b.exe', 1100, 'b');
             INSERT INTO system_1s (ts, cpu_pct, mem_used_mb) VALUES (1000,0,0),(1010,0,0);
             INSERT INTO sample_1s (ts, proc_id, cpu_pm, ws_kb, io_r, io_w, gpu_pm) VALUES
                (1000, 1, 100, 10, 1, 2, NULL), (1000, 2, 50, 5, 1, 1, 30),
                (1010, 1, 20, 10, 0, 0, NULL), (1010, 2, 900, 99, 9, 9, 900);",
        )
        .unwrap();
        let h = aplikace_historie(&c, "a", 0, 2000).unwrap();
        assert_eq!(h.len(), 2);
        assert!((h[0].cpu_pct - 15.0).abs() < 0.01);
        assert_eq!((h[0].ws_bytes, h[0].gpu_pct), (15 * 1024, Some(3.0)));
        assert!((h[1].cpu_pct - 2.0).abs() < 0.01, "cizí pid se nepočítá");
        assert_eq!(h[1].gpu_pct, None);
        let n = nedavne(&c, 1050).unwrap();
        assert_eq!(n.len(), 2);
    }
}
