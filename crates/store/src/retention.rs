//! Retenční kaskáda (SPEC kap. 8) — běží v zapisovacím vlákně služby
//! na BELOW_NORMAL prioritě, jeden krok za minutu.
//!
//! v3 naostro: před smazáním se agreguje (avg + max, ať špička nezmizí):
//!
//! ```text
//! sample_1s   → 1 hodina  → agreguj do sample_10s → smaž
//! sample_10s  → 7 dní     → agreguj do sample_1m  → smaž
//! sample_1m   → 1 rok     → smaž
//! event/incident → navždy (jsou malé)
//! sit_10s, top_druh_10s, teplota_disku → 25 hodin → smaž (viz prehled.rs)
//! ```
//!
//! Hranice řezu se zarovnávají na velikost bucketu — jinak by se
//! poslední, nekompletní bucket zapsal napůl a zbytek řádků by pak
//! INSERT OR IGNORE zahodil. core_1s se neagreguje (per-jádro detail
//! má smysl jen čerstvý), jen maže.
//!
//! Zátěž procesu se průměruje přes CELÝ kbelík, ne jen přes sekundy,
//! kdy proces žil (viz [`zhusti_vzorky`]).

use rusqlite::{Connection, Transaction, TransactionBehavior};

/// Retence surových 1s vzorků: 1 hodina.
const KEEP_1S_S: i64 = 3600;
/// Retence 10s agregátů: 7 dní.
const KEEP_10S_S: i64 = 7 * 86_400;
/// Retence 1m agregátů: 1 rok.
const KEEP_1M_S: i64 = 366 * 86_400;

/// Jména instancí procesů (`proc_names_v`) se drží o hodinu déle než
/// poslední 1m vzorky — řádek instance se obnovuje jen jednou za pět
/// minut, takže vzorek bývá o kus novější než jeho `last_ts`.
const KEEP_NAMES_SLACK_S: i64 = 3600;

/// Provede dávku SQL v jedné transakci, která se při chybě VRÁTÍ.
///
/// Dřív kroky posílaly holé `BEGIN; … COMMIT;` přes `execute_batch`.
/// Když příkaz uprostřed selhal (typicky SQLITE_BUSY, protože cizí
/// nástroj nad databází držel zápisový zámek déle než busy_timeout),
/// dávka skončila chybou dřív, než došla ke COMMIT — a zapisovací
/// spojení zůstalo navždy uvnitř transakce. Každý další insert_tick
/// pak padal na „cannot start a transaction within a transaction"
/// a do restartu služby se nezapsal jediný vzorek; události zapsané
/// mimo transakci se při ukončení zahodily rollbackem. `Transaction`
/// při dropu bez commitu pošle ROLLBACK sám.
///
/// IMMEDIATE bere zápisový zámek hned na BEGIN: busy handler pak čeká
/// korektně, místo aby deferred transakce narazila na zámek až při
/// povýšení čtení na zápis (tam WAL vrací BUSY bez čekání).
fn in_tx(conn: &Connection, sql: &str) -> Result<(), rusqlite::Error> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    tx.execute_batch(sql)?;
    tx.commit()
}

/// SQL, které zhustí vzorky procesů z `z` do `kam` po `krok` sekundách.
///
/// Součet se dělí počtem systémových vzorků kbelíku (`sys`), ne počtem
/// řádků procesu. AVG přes existující řádky dal procesu, který žil jednu
/// sekundu, zátěž té sekundy za celou minutu — a historie aplikace je
/// součet přes procesy, takže kompilace s šedesáti sekundovými procesy
/// za sebou vyšla na šedesát jader místo jednoho. Maxima zůstávají.
///
/// Dělitel není nikdy menší než počet řádků procesu (systémový řádek
/// může chybět). `gpu_pm` NULL = neměřilo se a NULL zůstane. Zaokrouhluje
/// se: ořezávání by drobné podíly krátkých procesů systematicky mazalo.
fn zhusti_vzorky(z: &str, kam: &str, sys: &str, krok: i64, cut: i64) -> String {
    // V 1s tabulce maxima ještě nejsou, špičkou je vzorek sám.
    let max = if z == "sample_1s" { "" } else { "_max" };
    let prumer = |sl: &str| {
        format!("CAST(ROUND(SUM(s.{sl}) * 1.0 / MAX(COALESCE(n.n, 0), COUNT(*))) AS INTEGER)")
    };
    format!(
        "INSERT OR IGNORE INTO {kam}
            (ts, proc_id, cpu_pm, cpu_pm_max, ws_kb, io_r, io_w, gpu_pm, gpu_pm_max)
        SELECT (s.ts/{krok})*{krok}, s.proc_id, {}, MAX(s.cpu_pm{max}), {}, {}, {},
               {}, MAX(s.gpu_pm{max})
        FROM {z} s
        LEFT JOIN (SELECT ts/{krok} AS k, COUNT(*) AS n FROM {sys}
                   WHERE ts < {cut} GROUP BY ts/{krok}) n ON n.k = s.ts/{krok}
        WHERE s.ts < {cut} GROUP BY s.ts/{krok}, s.proc_id;",
        prumer("cpu_pm"),
        prumer("ws_kb"),
        prumer("io_r"),
        prumer("io_w"),
        prumer("gpu_pm"),
    )
}

/// Jeden krok retenční kaskády.
pub fn tick(conn: &Connection) -> Result<(), rusqlite::Error> {
    let now = chrono_now_unix();

    // ── 1s → 10s (zarovnáno na 10 s) ──
    let cut = (now - KEEP_1S_S) / 10 * 10;
    let vzorky = zhusti_vzorky("sample_1s", "sample_10s", "system_1s", 10, cut);
    in_tx(
        conn,
        &format!(
            "INSERT OR IGNORE INTO system_10s
            (ts, cpu_pct, cpu_pct_max, mem_used_mb, net_rx_bps, net_tx_bps,
             gpu_pct, gpu_pct_max, gpu_temp_c, cpu_temp_c, cpu_clock_mhz)
        SELECT (ts/10)*10, AVG(cpu_pct), MAX(cpu_pct),
               CAST(AVG(mem_used_mb) AS INTEGER),
               CAST(AVG(net_rx_bps) AS INTEGER), CAST(AVG(net_tx_bps) AS INTEGER),
               AVG(gpu_pct), MAX(gpu_pct), AVG(gpu_temp_c), AVG(cpu_temp_c),
               CAST(AVG(cpu_clock_mhz) AS INTEGER)
        FROM system_1s WHERE ts < {cut} GROUP BY ts/10;
        {vzorky}
        INSERT OR IGNORE INTO disk_10s (ts, disk, r_bps, w_bps)
        SELECT (ts/10)*10, disk, CAST(AVG(r_bps) AS INTEGER),
               CAST(AVG(w_bps) AS INTEGER)
        FROM disk_1s WHERE ts < {cut} GROUP BY ts/10, disk;
        DELETE FROM system_1s WHERE ts < {cut};
        DELETE FROM sample_1s WHERE ts < {cut};
        DELETE FROM disk_1s   WHERE ts < {cut};
        DELETE FROM core_1s   WHERE ts < {cut};"
        ),
    )?;

    // ── 10s → 1m (zarovnáno na 60 s); avg z avg je OK — buckety mají
    // stejnou váhu, max se přenáší jako max z max ──
    let cut = (now - KEEP_10S_S) / 60 * 60;
    let vzorky = zhusti_vzorky("sample_10s", "sample_1m", "system_10s", 60, cut);
    in_tx(
        conn,
        &format!(
            "INSERT OR IGNORE INTO system_1m
            (ts, cpu_pct, cpu_pct_max, mem_used_mb, net_rx_bps, net_tx_bps,
             gpu_pct, gpu_pct_max, gpu_temp_c, cpu_temp_c, cpu_clock_mhz)
        SELECT (ts/60)*60, AVG(cpu_pct), MAX(cpu_pct_max),
               CAST(AVG(mem_used_mb) AS INTEGER),
               CAST(AVG(net_rx_bps) AS INTEGER), CAST(AVG(net_tx_bps) AS INTEGER),
               AVG(gpu_pct), MAX(gpu_pct_max), AVG(gpu_temp_c), AVG(cpu_temp_c),
               CAST(AVG(cpu_clock_mhz) AS INTEGER)
        FROM system_10s WHERE ts < {cut} GROUP BY ts/60;
        {vzorky}
        INSERT OR IGNORE INTO disk_1m (ts, disk, r_bps, w_bps)
        SELECT (ts/60)*60, disk, CAST(AVG(r_bps) AS INTEGER),
               CAST(AVG(w_bps) AS INTEGER)
        FROM disk_10s WHERE ts < {cut} GROUP BY ts/60, disk;
        DELETE FROM system_10s WHERE ts < {cut};
        DELETE FROM sample_10s WHERE ts < {cut};
        DELETE FROM disk_10s   WHERE ts < {cut};"
        ),
    )?;

    // ── přehled po 10 s (provoz sítě, nejnáročnější aplikace) → den ──
    let cut = now - crate::prehled::DRZET_S;
    in_tx(
        conn,
        &format!(
            "DELETE FROM sit_10s WHERE ts < {cut};
             DELETE FROM top_druh_10s WHERE ts < {cut};
             DELETE FROM teplota_disku WHERE ts < {cut};"
        ),
    )?;
    // Číselníky jednou za hodinu: adresa serveru nesmí přežít provoz,
    // ke kterému patřila.
    if now / 60 % 60 == 0 {
        in_tx(
            conn,
            "DELETE FROM prov_cil WHERE id NOT IN (SELECT cil_id FROM sit_10s);
             DELETE FROM prov_app WHERE id NOT IN (SELECT app_id FROM sit_10s)
                AND id NOT IN (SELECT app_id FROM top_druh_10s);",
        )?;
    }

    // ── 1m → po roce pryč ──
    // Spolu se vzorky odchází i jména instancí, na které už žádný
    // vzorek neukazuje — instance procesů přibývají s každým spuštěním,
    // takže bez řezu by tabulka rostla do nekonečna.
    let cut = now - KEEP_1M_S;
    let names_cut = cut - KEEP_NAMES_SLACK_S;
    in_tx(
        conn,
        &format!(
            "DELETE FROM system_1m WHERE ts < {cut};
        DELETE FROM sample_1m WHERE ts < {cut};
        DELETE FROM disk_1m   WHERE ts < {cut};
        DELETE FROM proc_names_v WHERE last_ts < {names_cut};"
        ),
    )?;

    Ok(())
}

/// Unix čas bez závislosti na chrono crate.
fn chrono_now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;

    // Kaskáda: staré 1s vzorky se agregují do 10s (avg+max) a smažou.
    #[test]
    fn cascade_aggregates_before_delete() {
        let conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&conn).unwrap();
        let old = chrono_now_unix() - KEEP_1S_S - 100;
        let bucket = old / 10 * 10;
        // Dva vzorky v jednom bucketu: cpu 10 % a 30 % → avg 20, max 30;
        // teplota CPU 40 a 60 °C → avg 50.
        for (ts, cpu) in [(bucket, 10.0), (bucket + 1, 30.0)] {
            conn.execute(
                "INSERT INTO system_1s (ts, cpu_pct, mem_used_mb, cpu_temp_c)
                 VALUES (?1, ?2, 1000, ?3)",
                params![ts, cpu, cpu + 30.0],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO sample_1s (ts, proc_id, cpu_pm, ws_kb) VALUES (?1, 42, ?2, 500)",
                params![ts, (cpu * 10.0) as i64],
            )
            .unwrap();
        }
        tick(&conn).unwrap();

        let n1s: i64 = conn
            .query_row("SELECT COUNT(*) FROM system_1s", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n1s, 0, "staré 1s vzorky mají být smazané");
        let (avg, max, teplota): (f64, f64, f64) = conn
            .query_row(
                "SELECT cpu_pct, cpu_pct_max, cpu_temp_c FROM system_10s WHERE ts = ?1",
                params![bucket],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert!((avg - 20.0).abs() < 0.01, "avg: {avg}");
        assert!((max - 30.0).abs() < 0.01, "max: {max}");
        assert!((teplota - 50.0).abs() < 0.01, "teplota CPU: {teplota}");
        let (pm, pm_max): (i64, i64) = conn
            .query_row(
                "SELECT cpu_pm, cpu_pm_max FROM sample_10s WHERE ts = ?1 AND proc_id = 42",
                params![bucket],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(pm, 200);
        assert_eq!(pm_max, 300);
    }

    /// Systémové vzorky na `sekundy` od `od` a v každé `procs(i)`:
    /// (pid, cpu ‰, ws kB, gpu ‰).
    fn napln(
        conn: &Connection,
        od: i64,
        sekundy: i64,
        procs: impl Fn(i64) -> Vec<(i64, i64, i64, Option<i64>)>,
    ) {
        for i in 0..sekundy {
            conn.execute(
                "INSERT INTO system_1s (ts, cpu_pct, mem_used_mb) VALUES (?1, 1, 1)",
                params![od + i],
            )
            .unwrap();
            for (pid, cpu, ws, gpu) in procs(i) {
                conn.execute(
                    "INSERT INTO sample_1s (ts, proc_id, cpu_pm, ws_kb, io_r, io_w, gpu_pm)
                     VALUES (?1, ?2, ?3, ?4, 1000, 0, ?5)",
                    params![od + i, pid, cpu, ws, gpu],
                )
                .unwrap();
            }
        }
    }

    // Šedesát procesů po sekundě za sebou = pořád jeden proces, ne
    // šedesát najednou. Součet přes procesy musí sedět i v 1m bodě.
    #[test]
    fn kratke_procesy_se_nescitaji_jako_soubezne() {
        let conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&conn).unwrap();
        let od = (chrono_now_unix() - KEEP_10S_S - 600) / 60 * 60;
        napln(&conn, od, 60, |i| vec![(1000 + i, 100, 60_000, Some(300)), (7, 40, 500, None)]);
        // Oba stupně proběhnou v jednom kroku, vzorky jsou starší než týden.
        tick(&conn).unwrap();
        let (cpu, max, ws, io, gpu): (i64, i64, i64, i64, i64) = conn
            .query_row(
                "SELECT SUM(cpu_pm), MAX(cpu_pm_max), SUM(ws_kb), SUM(io_r), SUM(gpu_pm)
                 FROM sample_1m WHERE ts = ?1 AND proc_id >= 1000",
                params![od],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();
        // Zaokrouhlení po procesech smí součet posunout, ne znásobit.
        assert!((60..=130).contains(&cpu), "cpu {cpu} ‰, čekáno kolem 100");
        assert_eq!(max, 100, "špička krátkého procesu zůstává");
        assert_eq!(ws, 60_000);
        assert!((950..=1050).contains(&io), "čtení {io}");
        assert!((290..=310).contains(&gpu), "gpu {gpu}");
        // Proces, který běžel celou dobu, má svůj průměr; GPU neznámé.
        let stalice: (i64, i64, Option<i64>) = conn
            .query_row(
                "SELECT cpu_pm, ws_kb, gpu_pm FROM sample_1m WHERE ts = ?1 AND proc_id = 7",
                params![od],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(stalice, (40, 500, None));
    }

    // Kbelík, ve kterém služba naběhla, se dělí jen tím, co se opravdu
    // měřilo; bez systémových řádků zůstane průměr přes řádky procesu.
    #[test]
    fn neuplny_kbelik_se_nezredi() {
        let conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&conn).unwrap();
        let b = (chrono_now_unix() - KEEP_1S_S - 600) / 10 * 10;
        napln(&conn, b + 7, 3, |_| vec![(7, 90, 900, None)]);
        for i in 0..2 {
            conn.execute(
                "INSERT INTO sample_1s (ts, proc_id, cpu_pm, ws_kb) VALUES (?1, 7, 50, 100)",
                params![b + 20 + i],
            )
            .unwrap();
        }
        tick(&conn).unwrap();
        let cpu = |ts: i64| -> i64 {
            conn.query_row(
                "SELECT cpu_pm FROM sample_10s WHERE ts = ?1 AND proc_id = 7",
                params![ts],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!((cpu(b), cpu(b + 20)), (90, 50));
    }

    // Krok, který selže uprostřed dávky, nesmí nechat spojení viset
    // v transakci — jinak by se do restartu služby nezapsal žádný vzorek.
    #[test]
    fn selhany_krok_vrati_transakci() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&conn).unwrap();
        let old = chrono_now_unix() - KEEP_1S_S - 100;
        conn.execute(
            "INSERT INTO system_1s (ts, cpu_pct, mem_used_mb) VALUES (?1, 5.0, 1000)",
            params![old],
        )
        .unwrap();
        // Chybějící tabulka shodí třetí příkaz dávky, první dva už proběhly.
        conn.execute_batch("DROP TABLE disk_10s;").unwrap();
        assert!(tick(&conn).is_err(), "krok měl selhat");
        assert!(conn.is_autocommit(), "spojení zůstalo v transakci");
        let n10: i64 = conn
            .query_row("SELECT COUNT(*) FROM system_10s", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n10, 0, "napůl provedený krok se nevrátil");
        // Zápis vzorků (insert_tick) musí jít dál.
        conn.transaction()
            .expect("nová transakce")
            .commit()
            .unwrap();
    }

    // Mazání jmen instancí běží každou minutu v zápisové transakci —
    // musí jít přes index, ne průchodem celé (roční) tabulky.
    #[test]
    fn mazani_jmen_jde_pres_index() {
        let conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&conn).unwrap();
        let plan: Vec<String> = conn
            .prepare("EXPLAIN QUERY PLAN DELETE FROM proc_names_v WHERE last_ts < 100")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(3))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert!(
            plan.iter().any(|d| d.contains("proc_names_v_last")),
            "plán nepoužívá index: {plan:?}"
        );
    }

    // Cizí zapisovatel držící zámek: krok skončí BUSY, ale spojení se
    // z toho vzpamatuje a další krok po uvolnění zámku projde.
    #[test]
    fn zamek_ciziho_zapisovatele_nezablokuje_spojeni() {
        let dir = std::env::temp_dir().join("winsent-test-retence-busy");
        let _ = std::fs::remove_dir_all(&dir);
        let db = dir.join("s.db");
        let conn = crate::open(&db).unwrap();
        conn.busy_timeout(std::time::Duration::from_millis(50))
            .unwrap();
        let cizi = Connection::open(&db).unwrap();
        cizi.execute_batch("BEGIN IMMEDIATE;").unwrap();
        assert!(tick(&conn).is_err(), "krok měl narazit na zámek");
        assert!(conn.is_autocommit(), "spojení zůstalo v transakci");
        cizi.execute_batch("COMMIT;").unwrap();
        tick(&conn).expect("po uvolnění zámku má krok projít");
    }
}
