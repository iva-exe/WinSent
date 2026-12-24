// Lokální síť: paměť zařízení společná pro celou aplikaci a hlídání
// nových, i když je otevřená jiná sekce.
//
// Hlídá se jen síť, ve které uživatel Lokální síť už otevřel a kterou má
// Windows za soukromou, jen při otevřeném okně a jednou za půl hodiny.
import { invoke } from '@tauri-apps/api/core';
import { Pamet } from '$lib/lan.js';

export const pamet = new Pamet();
/// `nove` = kolik nových zařízení uživatel ještě neviděl; `otevreno` =
/// Lokální síť je na obrazovce a načítá si sama.
export const hlidka = $state({ nove: 0, otevreno: false });

const TIK = 5 * 60_000;
const HLEDAT_PO = 30 * 60;

async function tik() {
	if (document.hidden || hlidka.otevreno) return;
	try {
		const p = await invoke('lan_prehled', { sit: null });
		if (hlidka.otevreno) return;
		const s = p.site.find((x) => x.index === p.vybrana);
		const brana = p.zarizeni.find((z) => z.brana)?.mac;
		if (!(s?.kategorie >= 1) || !brana || !pamet.zna(brana)) {
			hlidka.nove = 0;
			return;
		}
		const ted = Math.floor(Date.now() / 1000);
		pamet.videno(brana, p.zarizeni, ted);
		hlidka.nove = pamet.neohlasena(brana);
		if (!p.hleda && !(p.hledano_ts && ted - p.hledano_ts < HLEDAT_PO))
			await invoke('lan_prohledat', { sit: p.vybrana, sama: true });
	} catch {
		/* bez sítě není co hlídat */
	}
}

export function hlidej() {
	const prvni = setTimeout(tik, 60_000);
	const t = setInterval(tik, TIK);
	return () => {
		clearTimeout(prvni);
		clearInterval(t);
	};
}
