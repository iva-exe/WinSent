// Lokální síť: jména a druhy zařízení, jejich rozmístění v grafu
// a co si o nich aplikace pamatuje.

export const DRUHY = {
	internet: 'Internet',
	router: 'Směrovač',
	ap: 'Přístupový bod Wi-Fi',
	pocitac: 'Počítač',
	notebook: 'Notebook',
	telefon: 'Telefon',
	tablet: 'Tablet',
	tv: 'Televize',
	repro: 'Reproduktor',
	tiskarna: 'Tiskárna',
	nas: 'Síťový disk',
	kamera: 'Kamera',
	konzole: 'Herní konzole',
	domacnost: 'Chytrá domácnost',
	nezname: 'Neznámé zařízení'
};

/// Skupiny v seznamu a v grafu: jméno a druhy, které do ní patří.
export const SKUPINY = [
	['směrovač a Wi-Fi', ['router', 'ap']],
	['počítače', ['pocitac', 'notebook', 'nas']],
	['telefony a tablety', ['telefon', 'tablet']],
	['televize a zvuk', ['tv', 'repro', 'konzole']],
	['domácnost', ['domacnost', 'kamera', 'tiskarna']],
	['neznámá', ['nezname']]
];

export function skupina(z) {
	const i = z.brana ? 0 : SKUPINY.findIndex(([, druhy]) => druhy.includes(z.druh));
	return i < 0 ? SKUPINY.length - 1 : i;
}

/// Zařízení, které o sobě nic neřeklo: jak mu říkat a podle čeho se poznalo.
export const POZNANO = {
	ios: ['iPhone nebo iPad', 'otevřený port 62078, ten mají jen iPhony a iPady'],
	tuya: ['Zařízení Tuya', 'otevřený port 6668, ten používají zařízení platformy Tuya (Smart Life)'],
	jako_brana: ['Opakovač nebo přístupový bod', 'má stejnou správu jako tvůj směrovač'],
	soukroma: ['Nejspíš telefon', 'nic o sobě neříká a má vymyšlenou adresu, to dělají hlavně telefony a tablety']
};

/// Jak zařízení říkat: vlastní jméno, to, které hlásí, výrobce, druh.
export function jmenoZarizeni(z) {
	return z.vlastni || z.jmeno || POZNANO[z.poznano]?.[0] || z.vyrobce || DRUHY[z.druh] || DRUHY.nezname;
}

const cisloIp = (ip) => ip.split('.').reduce((a, b) => a * 256 + Number(b), 0);

// Kolik místa uzel zabere: s adresou, jen se jménem, jen ikona.
const ROZMERY = [
	[114, 80],
	[108, 66],
	[54, 54]
];

/// Jak podrobně popisovat, aby se uzly vešly: 0 všechno, 1 bez adres,
/// 2 jen ikony.
export function tesnost(n, w, h) {
	const plocha = Math.max(1, w * h);
	return ROZMERY.findIndex(([a, b], i) => i === 2 || (n * a * b) / plocha < 0.55);
}

/// Místa v grafu: internet nahoře, směrovač uprostřed, tenhle počítač
/// dole a ostatní kolem. Když se na jednu dráhu nevejdou, střídají se
/// na víc. `misto` je uložená poloha z tažení (0–1).
export function rozmisti(uzly, w, celaVyska, uroven = 0) {
	const m = new Map();
	// Dole zůstává místo na legendu.
	const h = celaVyska - 34;
	const [cx, cy] = [w / 2, h * 0.47];
	const [rx, ry] = [Math.max(60, w / 2 - 76), Math.max(60, h / 2 - 62)];
	const ostatni = uzly
		.filter((u) => u.druh !== 'internet' && !u.brana && !u.ja)
		.sort((a, b) => skupina(a) - skupina(b) || cisloIp(a.ip) - cisloIp(b.ip));
	// Dokola po skupinách: vpravo zdola nahoru, vlevo shora dolů.
	const pul = Math.ceil(ostatni.length / 2);
	const strany = [ostatni.slice(0, pul), ostatni.slice(pul).reverse()];
	strany.forEach((strana, s) => {
		const n = strana.length;
		const drahy = n > 10 ? [1, 0.72, 0.45] : n > 4 ? [1, 0.6] : [1];
		strana.forEach((u, i) => {
			// Úhel od spodku; dole je místo pro počítač, nahoře pro internet.
			const uhel = ((26 + (126 * (i + 0.5)) / n) * Math.PI) / 180;
			const r = drahy[i % drahy.length];
			m.set(u.id, [cx + (s ? -1 : 1) * Math.sin(uhel) * rx * r, cy + Math.cos(uhel) * ry * Math.max(r, 0.7)]);
		});
	});
	for (const u of uzly) {
		if (u.druh === 'internet') m.set(u.id, [cx, 40]);
		else if (u.brana) m.set(u.id, [cx, cy]);
		else if (u.ja) m.set(u.id, [cx, h - 58]);
		if (u.misto) m.set(u.id, [u.misto[0] * w, u.misto[1] * celaVyska]);
	}
	const kraj = ROZMERY[uroven][0] / 2;
	const drz = ([x, y]) => [Math.min(w - kraj, Math.max(kraj, x)), Math.min(h - 40, Math.max(30, y))];
	for (const [id, p] of m) m.set(id, drz(p));

	// Co se překrývá, odstrčí se od sebe. Uzly, které někam patří (střed
	// a ručně přesunuté), stojí a uhýbají jen ostatní.
	const volne = new Set(ostatni.filter((u) => !u.misto).map((u) => u.id));
	const [bw, bh] = ROZMERY[uroven];
	const ids = [...m.keys()];
	// U stovek uzlů stačí pár kol; víc by zdržovalo okno.
	const kol = Math.min(80, Math.ceil(4000 / ids.length));
	for (let kolo = 0; kolo < kol; kolo++) {
		let hnulo = false;
		for (let i = 0; i < ids.length; i++) {
			for (let j = i + 1; j < ids.length; j++) {
				const [vi, vj] = [volne.has(ids[i]), volne.has(ids[j])];
				if (!vi && !vj) continue;
				const [a, b] = [m.get(ids[i]), m.get(ids[j])];
				const dx = b[0] - a[0];
				const dy = b[1] - a[1];
				const px = bw - Math.abs(dx);
				const py = bh - Math.abs(dy);
				if (px <= 0.5 || py <= 0.5) continue;
				hnulo = true;
				// Tudy, kudy je to blíž.
				const osa = px / bw < py / bh ? 0 : 1;
				const o = (osa ? py * (dy < 0 ? -1 : 1) : px * (dx < 0 ? -1 : 1)) / (vi && vj ? 2 : 1);
				if (vi) a[osa] -= o;
				if (vj) b[osa] += o;
				if (vi) m.set(ids[i], drz(a));
				if (vj) m.set(ids[j], drz(b));
			}
		}
		// Svislá čára od internetu k počítači zůstává volná.
		for (const id of volne) {
			const p = m.get(id);
			const d = p[0] - cx;
			if (Math.abs(d) < bw / 2 + 8) m.set(id, drz([cx + (d < 0 ? -1 : 1) * (bw / 2 + 8), p[1]]));
		}
		if (!hnulo) break;
	}
	return m;
}

/// Kde čára opouští uzel ve směru `v`: na kraji ikony, dolů až za popiskem.
export function okraj([x, y], v, dolu) {
	const kraj = (sirka, vyska) =>
		Math.min(v[0] ? sirka / Math.abs(v[0]) : Infinity, v[1] ? vyska / Math.abs(v[1]) : Infinity);
	let k = kraj(30, 29);
	if (v[1] > 0) {
		// Popisek je širší než ikona a začíná až pod ní.
		const p = kraj(50, dolu);
		if (p * v[1] > 24) k = Math.max(k, p);
	}
	return [x + v[0] * k, y + v[1] * k];
}

/// Rozdíl čítače směrovače. Bývá 32bitový a po 4 GB jde od nuly; po
/// restartu směrovače taky, to se pozná podle nesmyslné rychlosti.
export function rozdilCitace(pred, ted, sekund) {
	if (pred == null || ted == null || sekund <= 0) return null;
	const d = ted >= pred ? ted - pred : ted + 2 ** 32 - pred;
	const bps = d / sekund;
	return bps >= 0 && bps < 1.5e9 ? bps : null;
}

// ── paměť ──
// Po sítích (klíč je MAC směrovače): kdo tu byl, kdy poprvé a naposledy,
// vlastní jméno a místo v grafu. Zůstává jen v tomhle počítači.
const KLIC = 'winsent.lan';
const NEJVIC = 200;
const DEN = 86400;
const HODINA = 3600;

function cti() {
	try {
		const v = JSON.parse(localStorage.getItem(KLIC) ?? '{}');
		return v && typeof v === 'object' && !Array.isArray(v) ? v : {};
	} catch {
		return {};
	}
}

/// Uživatel o něm něco napsal; takové se samo nezapomene.
const popsane = (p) => !!(p.vlastni || p.druhVlastni || p.poznamka);

export class Pamet {
	#vse = cti();
	#ulozeno = 0;

	sit(klic, ted) {
		const s = (this.#vse[klic] ??= { od: ted, zarizeni: {} });
		if (typeof s.zarizeni !== 'object' || !s.zarizeni) s.zarizeni = {};
		return s;
	}

	/// Zapíše, kdo je teď v síti.
	videno(klic, zarizeni, ted) {
		const s = this.sit(klic, ted);
		let nove = false;
		for (const z of zarizeni) {
			if (z.ja) continue;
			const p = s.zarizeni[z.mac];
			if (!p) nove = true;
			// Na právě poznané síti je nové všechno, tam se nehlásí nic.
			const zaznam = (s.zarizeni[z.mac] ??= { prvni: ted, ...(ted - s.od > HODINA && { hlasit: true }) });
			if (z.online) zaznam.naposledy = ted;
			// Co zařízení řeklo dřív, platí, i když je teď vypnuté.
			for (const k of ['ip', 'jmeno', 'vyrobce', 'model', 'nahodna_mac', 'poznano'])
				if (z[k]) zaznam[k] = z[k];
			if (z.druh !== 'nezname') zaznam.druh = z.druh;
		}
		if (nove || ted - this.#ulozeno > 60) this.uloz(ted);
	}

	/// Otevřel už uživatel někdy Lokální síť v téhle síti?
	zna(klic) {
		return Object.hasOwn(this.#vse, klic);
	}

	/// Nová zařízení, o kterých uživatel ještě neví.
	neohlasena(klic) {
		return Object.values(this.#vse[klic]?.zarizeni ?? {}).filter((z) => z.hlasit).length;
	}

	prohlednuto(klic, ted) {
		if (!this.neohlasena(klic)) return;
		for (const z of Object.values(this.#vse[klic].zarizeni)) delete z.hlasit;
		this.uloz(ted);
	}

	zmen(klic, mac, zmena, ted) {
		const s = this.sit(klic, ted);
		s.zarizeni[mac] = { prvni: ted, ...s.zarizeni[mac], ...zmena };
		this.uloz(ted);
	}

	zapomen(klic, mac, ted) {
		delete this.sit(klic, ted).zarizeni[mac];
		this.uloz(ted);
	}

	srovnej(klic, ted) {
		for (const z of Object.values(this.sit(klic, ted).zarizeni)) delete z.misto;
		this.uloz(ted);
	}

	uloz(ted) {
		this.#ulozeno = ted;
		for (const s of Object.values(this.#vse)) {
			const z = Object.entries(s.zarizeni ?? {});
			if (z.length <= NEJVIC) continue;
			z.sort((a, b) => popsane(b[1]) - popsane(a[1]) || (b[1].naposledy ?? 0) - (a[1].naposledy ?? 0));
			s.zarizeni = Object.fromEntries(z.slice(0, NEJVIC));
		}
		try {
			localStorage.setItem(KLIC, JSON.stringify(this.#vse));
		} catch {
			/* bez úložiště se zařízení pamatují jen do zavření okna */
		}
	}
}

/// Zařízení z přehledu doplněná o paměť, a k nim ta, která tu teď nejsou.
export function spoj(zarizeni, sit, ted) {
	const out = zarizeni.map((z) => {
		const p = sit.zarizeni[z.mac] ?? {};
		return {
			...z,
			id: z.mac || z.ip,
			druh: p.druhVlastni || (z.druh === 'nezname' ? (p.druh ?? z.druh) : z.druh),
			jmeno: z.jmeno ?? p.jmeno ?? null,
			model: z.model ?? p.model ?? null,
			poznano: z.poznano ?? p.poznano ?? null,
			vlastni: p.vlastni ?? '',
			druhVlastni: p.druhVlastni ?? '',
			poznamka: p.poznamka ?? '',
			misto: p.misto,
			prvni: p.prvni,
			naposledy: p.naposledy,
			// Na právě poznané síti je nové všechno, tam to nic neříká.
			nove: !z.ja && !!p.prvni && ted - p.prvni < DEN && p.prvni - sit.od > HODINA
		};
	});
	const znam = new Set(zarizeni.map((z) => z.mac));
	for (const [mac, p] of Object.entries(sit.zarizeni)) {
		if (znam.has(mac) || !p.ip || !p.naposledy) continue;
		// Telefony si adresu mění, stará už se nevrátí.
		if (ted - p.naposledy > (p.nahodna_mac ? 2 : 30) * DEN && !popsane(p)) continue;
		out.push({
			dalsi_ip: [],
			sluzby: [],
			hlasi: [],
			porty: null,
			vlastni: '',
			druhVlastni: '',
			poznamka: '',
			...p,
			id: mac,
			mac,
			druh: p.druhVlastni || p.druh || 'nezname',
			ja: false,
			brana: false,
			online: false,
			nove: false,
			zPameti: true
		});
	}
	return out;
}

export function pred(ts, ted) {
	const s = Math.max(0, ted - ts);
	if (s < 90) return 'před chvílí';
	if (s < 5400) return `před ${Math.round(s / 60)} min`;
	if (s < DEN) return `před ${Math.round(s / 3600)} h`;
	return new Date(ts * 1000).toLocaleDateString('cs-CZ', { day: 'numeric', month: 'numeric' });
}

const stredni = (v) => v.toSorted((a, b) => a - b)[v.length >> 1];

/// Kde to vázne, podle posledních měření odezvy (null = ztraceno).
/// Vrací [stav, věta]; stav 'meri' | 'ok' | 'vazne'.
export function kdeVazne(mereni, wifi) {
	const v = mereni.slice(-20);
	if (v.length < 5) return ['meri', 'Měří se…'];
	const rada = (k) => {
		const ok = v.map((m) => m[k]).filter((x) => x != null);
		return { ztrata: 1 - ok.length / v.length, ms: ok.length ? stredni(ok) : null };
	};
	const [s, p, i] = [rada('smerovac'), rada('poskytovatel'), rada('internet')];
	const zaklad = s.ms ?? 0;
	const spatny = (r) => r.ztrata > 0.12 || r.ms - zaklad > 100;
	const venku = spatny(i);
	// Směrovač, který na ping nikdy neodpoví, není porucha, když internet jde.
	const mlci = s.ms == null && !venku;
	if (!mlci && (s.ztrata > 0.12 || s.ms > 30))
		return ['vazne', `Vázne to doma, mezi počítačem a směrovačem${wifi ? ' (Wi-Fi)' : ''}.`];
	if (!venku) return ['ok', 'V pořádku.'];
	// Stroje poskytovatele na ping odpovídat nemusí, samy o sobě nic neznamenají.
	if (!v.at(-1).poskytovatel_znam) return ['vazne', 'Doma je to v pořádku, vázne to za směrovačem.'];
	return spatny(p)
		? ['vazne', 'Doma je to v pořádku, vázne to u poskytovatele.']
		: ['vazne', 'Doma i u poskytovatele je to v pořádku, vázne to dál v internetu.'];
}
