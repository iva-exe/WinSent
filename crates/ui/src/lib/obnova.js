// Pravidelné načítání dat sekce: skryté okno se neptá, po zobrazení se
// načte hned a po chybě se zkouší znovu po pár sekundách.
//
//   onMount(() => obnovuj(load, 60_000));
//
// `nacti` vrací false, když se načíst nepodařilo.
const PO_CHYBE = 4000;

export function obnovuj(nacti, ms) {
	let casovac = null;
	let bezi = false;
	let konec = false;

	async function tik() {
		clearTimeout(casovac);
		if (konec || bezi || document.hidden) return;
		bezi = true;
		let ok = false;
		try {
			ok = (await nacti()) !== false;
		} catch {
			/* zkusí se znovu */
		}
		bezi = false;
		if (!konec) casovac = setTimeout(tik, ok ? ms : Math.min(ms, PO_CHYBE));
	}

	tik();
	document.addEventListener('visibilitychange', tik);
	return () => {
		konec = true;
		clearTimeout(casovac);
		document.removeEventListener('visibilitychange', tik);
	};
}
