// Záložní ikony od hostitele (`query_fallback_icon`, src-tauri/ikony.rs)
// pro řádky, ke kterým služba ikonu nemá: logo balíčku, DisplayIcon,
// zástupce ve Startu, přibalená ikona značky.
//
// Jedna cache pro celé UI — týž proces se ukazuje v Procesech, na Home
// i v síti, a dotaz stojí hostitele čtení registru a souborů. Ptá se jen
// jednou na klíč; výsledek „nic" se pamatuje taky (null), ať se
// neopakuje při každém překreslení.

import { invoke } from '@tauri-apps/api/core';

/// klíč → URL obrázku, nebo null (nic se nenašlo).
export const zalohy = $state({});

const bezi = new Set();

/// Jméno přibaleného SVG smí být jen tohle — URL se skládá z odpovědi
/// hostitele a nic jiného než soubor ze static/appikony nesmí vzniknout.
const JMENO_ZNACKY = /^[a-z0-9-]{1,64}$/;

function naUrl(r) {
	if (r?.druh === 'znacka') {
		return JMENO_ZNACKY.test(r.soubor) ? `/appikony/${r.soubor}.svg` : null;
	}
	if (r?.druh === 'obraz' && r.w > 0 && r.h > 0 && r.rgba?.length === r.w * r.h * 4) {
		const c = document.createElement('canvas');
		c.width = r.w;
		c.height = r.h;
		c.getContext('2d').putImageData(
			new ImageData(new Uint8ClampedArray(r.rgba), r.w, r.h),
			0,
			0
		);
		return c.toDataURL();
	}
	return null;
}

/// Strop cache. Klíče jsou po identitách, takže jich bývá pár desítek;
/// strop jen hlídá, ať dlouhý běh s krátkými procesy bez identity
/// nenafukuje paměť UI (hostitel má stejný strop).
const STROP = 512;
let pocet = 0;

function uloz(klic, url) {
	if (pocet >= STROP) {
		// Celá cache pryč; viditelné řádky se zeptají znovu (jejich
		// $effect čte `klic in zalohy`).
		for (const k of Object.keys(zalohy)) delete zalohy[k];
		pocet = 0;
	}
	pocet++;
	zalohy[klic] = url;
}

/// Klíč cache. Cesta je nejpevnější. Proces se klíčuje identitou
/// a jménem image — deset procesů téže aplikace je jeden dotaz a nový
/// PID po restartu programu nepřidá další záznam. Jen proces bez
/// identity jde po PID. Bez čeho se ptát (PID ≤ 4, třeba řádek
/// historie) → null: dotaz „nic" by jinak pod tímhle klíčem zůstal
/// a živý řádek by pak ikonu nedostal.
export function klicZalohy({ pid = 0, path = '', aumid = '', exe = '', klic = '' }) {
	if (path) return `p:${path.toLowerCase()}`;
	const jmeno = (exe || '').toLowerCase();
	if (pid > 4) return klic ? `id:${klic}:${jmeno}` : `pid:${pid}:${jmeno}`;
	if (aumid) return `a:${aumid}`;
	return null;
}

/// Požádá hostitele o záložní ikonu (jednou na klíč). Výsledek se
/// objeví v `zalohy[klic]`. `exe` hostitel porovná se jménem souboru
/// procesu `pid` — recyklované PID cizího programu ikonu nedá.
export function chciZalohu(klic, { pid = 0, path = '', aumid = '', exe = '' }) {
	if (!klic || klic in zalohy || bezi.has(klic)) return;
	bezi.add(klic);
	invoke('query_fallback_icon', {
		pid: pid > 4 ? pid : null,
		path: path || null,
		aumid: aumid || null,
		exe: exe || null
	})
		.then((r) => uloz(klic, r ? naUrl(r) : null))
		.catch(() => {
			// Starší hostitel příkaz nezná / proces mezitím skončil —
			// výsledek „nic", AppIcon pak kreslí lucide nebo monogram.
			uloz(klic, null);
		})
		.finally(() => bezi.delete(klic));
}
