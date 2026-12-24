// Plynulé rozbalení a sbalení seznamů, jedno chování pro celou aplikaci.
//
//   {#if otevreno}<div transition:rozbal>…</div>{/if}
//
// Řádky tabulky takhle zmenšovat nejde (řádek nemůže být nižší než jeho
// buňky), ty mají `rozbalRadky`.
import { slide } from 'svelte/transition';
import { cubicOut } from 'svelte/easing';

const MS = 200;
export const klid = () => document.hidden || matchMedia('(prefers-reduced-motion: reduce)').matches;

/// `od` = výška, ze které se roste: místo, které už zabírá „načítám…“.
export function rozbal(node, { ms = MS, od = 0 } = {}) {
	const duration = klid() ? 0 : ms;
	if (!od) return slide(node, { duration, easing: cubicOut });
	const h = node.offsetHeight;
	return {
		duration,
		easing: cubicOut,
		css: (t) => `overflow: hidden; height: ${od + (h - od) * t}px`
	};
}

/// Obsah se vyměnil na místě (dorazila data) a prvek je teď vyšší.
export function dorovnej(el, puvodni) {
	const h = el.offsetHeight;
	if (klid() || Math.abs(h - puvodni) < 2) return;
	el.animate([{ height: `${puvodni}px`, overflow: 'hidden' }, { height: `${h}px`, overflow: 'hidden' }], {
		duration: MS,
		easing: 'cubic-bezier(0.33, 1, 0.68, 1)'
	});
}

const KROKU = 16;

/// Prvek, který se řádkem opravdu posouvá: v širokém okně rámeček
/// tabulky, v úzkém celá stránka.
function posuvnik(el) {
	for (let p = el.parentElement; p; p = p.parentElement) {
		if (p.scrollHeight > p.clientHeight && /auto|scroll/.test(getComputedStyle(p).overflowY)) return p;
	}
	return document.scrollingElement;
}

/// Rozbalí (`smer` 1) nebo sbalí (−1) řádky `deti` pod řádkem `hlava`.
///
/// Řádky pod nimi se odsunou a děti se odkrývají hranou, která jede
/// s nimi. Hýbe se jen tím, co je vidět; rozložení tabulky se nepočítá.
/// Vrací funkci, která animaci hned ukončí. `konec` se volá vždy jednou.
export function rozbalRadky(hlava, deti, smer, konec) {
	if (klid() || !deti.length) {
		konec();
		return () => {};
	}
	const obal = posuvnik(hlava);
	const okno = obal.getBoundingClientRect();
	const shora = hlava.getBoundingClientRect().bottom;
	const H = deti.at(-1).getBoundingClientRect().bottom - shora;
	// Sbalení u konce seznamu: prohlížeč pak posune obsah o `dorovnat`,
	// protože pod ním už nic není. Ať k tomu dojede, a neskočí tam.
	const dorovnat =
		smer < 0 ? Math.max(0, Math.min(H, obal.scrollTop - Math.max(0, obal.scrollHeight - H - obal.clientHeight))) : 0;

	// p = jak moc je rozbaleno, 0–1.
	const prubeh = Array.from({ length: KROKU + 1 }, (_, i) => {
		const e = cubicOut(i / KROKU);
		return smer > 0 ? e : 1 - e;
	});
	const anim = [];
	const hybej = (el, snimek) => anim.push(el.animate(prubeh.map(snimek), { duration: MS, fill: 'both' }));
	const posun = (px) => (px ? `translateY(${px}px)` : 'none');

	for (const el of deti) {
		const r = el.getBoundingClientRect();
		if (r.top > okno.bottom) break;
		hybej(el, (p) => ({
			clipPath: `inset(0 0 ${Math.min(r.height, Math.max(0, r.bottom - shora - H * p))}px 0)`,
			transform: posun(dorovnat * (1 - p))
		}));
	}
	for (let el = deti.at(-1).nextElementSibling; el; el = el.nextElementSibling) {
		if (el.getBoundingClientRect().top - H > okno.bottom) break;
		hybej(el, (p) => ({ transform: posun((dorovnat - H) * (1 - p)) }));
	}
	if (dorovnat) {
		for (let el = hlava; el; el = el.previousElementSibling) {
			if (el.getBoundingClientRect().bottom + dorovnat < okno.top) break;
			hybej(el, (p) => ({ transform: posun(dorovnat * (1 - p)) }));
		}
	}

	// Všechno se děje pod spodním okrajem, není co ukazovat.
	if (!anim.length) {
		konec();
		return () => {};
	}

	let hotovo = false;
	const ukonci = () => {
		if (hotovo) return;
		hotovo = true;
		// Napřed skutečný stav, pak pustit posuny. Obráceně by řádky
		// na jeden snímek skočily zpátky.
		konec();
		for (const a of anim) a.cancel();
	};
	anim[0].onfinish = ukonci;
	// Pojistka: na konci animace visí skutečný stav tabulky.
	setTimeout(ukonci, MS + 150);
	return ukonci;
}
