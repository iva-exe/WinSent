//! Brána: model fyzického disku se čte ze správných offsetů.
//!
//! STORAGE_DEVICE_DESCRIPTOR má VendorIdOffset až na bajtu 12 —
//! před ním leží čtyři jednobajtové příznaky. Čtení od 8 a 12 bylo
//! o čtyři bajty vedle, takže se jako model bral vendor a v záznamu
//! stálo u disku jen „NVMe" nebo vůbec nic.

fn main() {
    let disks = win_sys::disk::open_disks();
    if disks.is_empty() {
        println!("OK: žádný fyzický disk k otevření (nic k ověření)");
        return;
    }
    let mut ctecka = win_sys::smart::Ctecka::default();
    let t = std::time::Instant::now();
    let zdravi = ctecka.kolo(1);
    let prvni = t.elapsed();
    let t = std::time::Instant::now();
    ctecka.kolo(2);
    println!("  kolo: první {prvni:?}, další {:?}", t.elapsed());
    let mut bad = 0;
    for d in &disks {
        let h = zdravi.iter().find(|h| h.index == d.index);
        println!(
            "  disk {} model={:?} smart={}",
            d.index,
            d.model,
            if h.is_some_and(|h| h.zmereno_ts.is_some()) { "ano" } else { "ne" }
        );
        if let Some(h) = h {
            // Sériové číslo se nevypisuje, jen jestli se přečetlo.
            let mut h = h.clone();
            h.seriove = format!("({} znaků)", h.seriove.len());
            println!("  {h:?}");
        }
        // Model složený z jediného slova jako „NVMe" nebo prázdný
        // znamená, že se přečetl špatný kus deskriptoru.
        let m = d.model.trim();
        if m.is_empty() || m.eq_ignore_ascii_case("NVMe") || m.len() < 5 {
            println!("  CHYBA: model disku {} vypadá uříznutě: {m:?}", d.index);
            bad += 1;
        }
    }
    if bad > 0 {
        println!("FAIL: {bad} disků bez použitelného modelu");
        std::process::exit(1);
    }
    println!("OK: modely disků čitelné ({} disků)", disks.len());
}
