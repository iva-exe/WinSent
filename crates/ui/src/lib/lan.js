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

/// Shluky v grafu a skupiny v seznamu: druhy v pořadí, jak jdou po sobě.
export const SHLUKY = {
	router: 'Směrovače',
	ap: 'Přístupové body',
	pocitac: 'Počítače',
	notebook: 'Notebooky',
	nas: 'Síťové disky',
	telefon: 'Telefony',
	tablet: 'Tablety',
	tv: 'Televize',
	repro: 'Reproduktory',
	konzole: 'Herní konzole',
	domacnost: 'Chytrá domácnost',
	kamera: 'Kamery',
	tiskarna: 'Tiskárny',
	nezname: 'Neznámá'
};
const PORADI = Object.keys(SHLUKY);

/// Zařízení, které o sobě nic neřeklo: jak mu říkat a podle čeho se poznalo.
export const POZNANO = {
	ios: ['iPhone nebo iPad', 'otevřený port 62078, ten mají jen iPhony a iPady'],
	tuya: ['Zařízení Tuya', 'otevřený port 6668, ten používají zařízení platformy Tuya (Smart Life)'],
	jako_brana: ['Opakovač nebo přístupový bod', 'má stejnou správu jako tvůj směrovač'],
	dotaz: ['', 'představilo se na dotaz, který používá aplikace jeho výrobce'],
	porty: ['', 'otevřený port, který mívá jen tenhle druh zařízení'],
	windows: ['Nejspíš Windows', 'na ping odpovídá stejně jako Windows'],
	krabicka: ['Chytrá krabička', 'nejspíš chytrá domácnost; odpovídá jako jednoduchý čip: zásuvka, žárovka, čidlo nebo spotřebič'],
	soukroma: ['Nejspíš telefon', 'nic o sobě neříká a má vymyšlenou adresu, to dělají hlavně telefony a tablety']
};

/// Je to jen odhad, který má uživatel potvrdit?
export const odhad = (z) => !z.druhVlastni && ['windows', 'krabicka', 'soukroma'].includes(z.poznano);

/// Neví se, co nebo čí to je: druh chybí, nebo je to jen odhad beze jména.
export const kPoznani = (z) => !z.ja && !z.brana && !z.vlastni && (z.druh === 'nezname' || odhad(z));

// Co dělá výrobce karty, jehož jméno samo nic neřekne.
const ZNACKY = [
	[/fantasia trading|^anker/i, 'Anker: vysavače, kamery a zvonky eufy, reproduktory Soundcore'],
	[/^apple/i, 'iPhone, iPad, Mac, hodinky, Apple TV nebo HomePod'],
	[/altobeam|espressif|beken|bouffalo|tuya|hi-flying|winner micro/i, 'čip do chytré domácnosti: zásuvky, žárovky, spotřebiče'],
	[/^amazon/i, 'Echo, Kindle, Fire TV, kamera Ring nebo Blink'],
	[/^google/i, 'Nest, Chromecast nebo telefon Pixel'],
	[/^samsung/i, 'telefon, televize nebo spotřebič'],
	[/^lg /i, 'televize nebo spotřebič'],
	[/xiaomi/i, 'telefon, vysavač, kamera nebo chytrá domácnost'],
	[/^tp-link/i, 'směrovač, opakovač, zásuvka nebo kamera'],
	[/azurewave|lite-?on|hon hai|^intel|cloud network/i, 'karta, která bývá v noteboocích a konzolích']
];

// Pod jakou značkou výrobce prodává, když se jmenuje jinak.
const znacka = (v) => (/^fantasia trading/i.test(v ?? '') ? 'Anker' : v);

export function coToMuzeByt(z) {
	if (z.nahodna_mac) return '';
	if (!z.vyrobce) return 'výrobce karty v registru chybí nebo se tají';
	return ZNACKY.find(([r]) => r.test(z.vyrobce))?.[1] ?? '';
}

/// Zařízení se síťovou kartou ze stejné série. Stejné krabičky ji mívají
/// společnou, takže když je jedna známá, prozradí i ostatní.
export function stejnaKarta(z, zarizeni) {
	if (z.nahodna_mac || !z.mac) return [];
	return zarizeni.filter((x) => x.id !== z.id && !x.ja && !x.brana && !x.nahodna_mac && x.mac?.slice(0, 8) === z.mac.slice(0, 8));
}

/// Jak zařízení říkat: vlastní jméno, to, které hlásí, značka, druh.
export function jmenoZarizeni(z) {
	const oboje = z.model && z.vyrobce_hlasi && !z.model.toLowerCase().startsWith(z.vyrobce_hlasi.toLowerCase());
	return (
		z.vlastni ||
		z.jmeno ||
		// Uživatel druh opravil, odhad už neplatí.
		(!z.druhVlastni && POZNANO[z.poznano]?.[0]) ||
		(oboje ? `${z.vyrobce_hlasi} ${z.model}` : z.model || z.vyrobce_hlasi) ||
		znacka(z.vyrobce) ||
		DRUHY[z.druh] ||
		DRUHY.nezname
	);
}

const cisloIp = (ip) => ip.split('.').reduce((a, b) => a * 256 + Number(b), 0);

// ── rozmístění ──
// Internet, směrovač a tenhle počítač stojí uprostřed pod sebou, ostatní
// jsou po stranách ve shlucích podle druhu, členové shluku pod sebou.

/// Podrobnost popisků: 0 jméno a adresa, 1 jen jméno, 2 jen ikony.
const RADEK = [38, 27, 36];
const NEJUZ = [132, 104, 70];
const NEJSIR = 196;
const HLAVA = 24;
const OKRAJ = 6;
const MEZERA = 10;
const DLAZDICE = 36;
/// Nahoře vpravo jsou tlačítka přiblížení.
const SHORA = 48;
/// Půl šířky středového sloupce.
const STRED = 62;

const naRadek = (sirka) => Math.max(1, Math.floor((sirka - 2 * OKRAJ) / DLAZDICE));
const vyskaShluku = (n, uroven, sirka) =>
	HLAVA + OKRAJ + RADEK[uroven] * (uroven === 2 ? Math.ceil(n / naRadek(sirka)) : n);

/// Rozdělí shluky do sloupců tak, aby byly podobně vysoké.
function doSloupcu(shluky, sloupcu, uroven, sirka) {
	const s = Array.from({ length: sloupcu }, () => ({ vyska: 0, shluky: [] }));
	const v = shluky.map((x) => ({ ...x, w: sirka, h: vyskaShluku(x.clenove.length, uroven, sirka) }));
	for (const x of v.toSorted((a, b) => b.h - a.h || a.poradi - b.poradi)) {
		const kam = s.reduce((a, b) => (b.vyska < a.vyska ? b : a));
		kam.shluky.push(x);
		kam.vyska += x.h + MEZERA;
	}
	for (const x of s) x.shluky.sort((a, b) => a.poradi - b.poradi);
	return s;
}

/// Co se nevejde ani jako ikony, zůstane jen v seznamu: největší shluky
/// přijdou o poslední řádky, tedy o zařízení, která zrovna nejsou v síti.
function zkrat(sloupec, vyska, sirka) {
	const n = naRadek(sirka);
	while (sloupec.shluky.length && sloupec.vyska - MEZERA > vyska) {
		const s = sloupec.shluky.reduce((a, b) => (b.h > a.h ? b : a));
		if (s.clenove.length <= n) return;
		const zbyde = (Math.ceil(s.clenove.length / n) - 1) * n;
		s.navic = (s.navic ?? 0) + s.clenove.length - zbyde;
		s.clenove = s.clenove.slice(0, zbyde);
		s.h -= RADEK[2];
		sloupec.vyska -= RADEK[2];
	}
}

/// Místa v grafu. `mistaShluku` jsou uložené polohy středů z tažení
/// (0–1). Vrací podrobnost popisků, středy uzlů a obdélníky shluků.
export function rozmisti(uzly, w, celaVyska, mistaShluku = {}) {
	// Dole zůstává místo na legendu.
	const h = celaVyska - 34;
	const podle = new Map();
	for (const u of uzly) {
		if (u.druh === 'internet' || u.brana || u.ja) continue;
		const druh = SHLUKY[u.druh] ? u.druh : 'nezname';
		if (!podle.has(druh)) podle.set(druh, []);
		podle.get(druh).push(u);
	}
	const vsechny = [...podle].map(([druh, clenove]) => ({
		druh,
		poradi: PORADI.indexOf(druh),
		clenove: clenove.toSorted((a, b) => b.online - a.online || cisloIp(a.ip) - cisloIp(b.ip))
	}));
	// V úzkém okně by po stranách nezbylo místo; střed jde ke kraji.
	const uzke = w < 2 * (STRED + 2 * MEZERA + NEJUZ[0]);
	const cx = uzke ? STRED + 6 : w / 2;
	const volno = (uzke ? w - cx : w / 2) - STRED - 2 * MEZERA;
	const sirka = (k) => Math.min(NEJSIR, (volno - (k - 1) * MEZERA) / k);
	const stran = uzke ? 1 : 2;
	let [uroven, k, sloupce] = [2, 1, null];
	hledani: for (const u of [0, 1, 2]) {
		for (let n = 1; n <= 4 && (n === 1 || sirka(n) >= NEJUZ[u]); n++) {
			if (sirka(n) < NEJUZ[u] && u < 2) break;
			const s = doSloupcu(vsechny, n * stran, u, sirka(n));
			// Kdyby se nevešlo nic, platí poslední pokus.
			[uroven, k, sloupce] = [u, n, s];
			if (s.every((x) => x.vyska - MEZERA <= h - SHORA)) break hledani;
		}
	}
	const sw = sirka(k);
	if (uroven === 2) for (const s of sloupce ?? []) zkrat(s, h - SHORA, sw);
	const shluky = [];
	(sloupce ?? []).forEach((s, i) => {
		// Nejdřív sloupce u středu, střídavě vpravo a vlevo.
		const strana = uzke || i % 2 === 0 ? 1 : -1;
		const kolikaty = uzke ? i : i >> 1;
		const x = cx + strana * (STRED + MEZERA + kolikaty * (sw + MEZERA) + sw / 2);
		let y = Math.max(SHORA, (h - s.vyska + MEZERA) / 2);
		for (const o of s.shluky) {
			let stred = [x, y + o.h / 2];
			const m = mistaShluku[o.druh];
			if (m) stred = [m[0] * w, m[1] * celaVyska];
			stred = [
				Math.max(o.w / 2 + 4, Math.min(w - o.w / 2 - 4, stred[0])),
				Math.max(o.h / 2 + 4, Math.min(h - o.h / 2, stred[1]))
			];
			shluky.push({ druh: o.druh, clenove: o.clenove, navic: o.navic ?? 0, x: stred[0], y: stred[1], w: o.w, h: o.h });
			y += o.h + MEZERA;
		}
	});
	const mista = new Map();
	for (const u of uzly) {
		const p = u.druh === 'internet' ? [cx, 40] : u.brana ? [cx, h * 0.47] : u.ja ? [cx, h - 58] : null;
		if (!p) continue;
		const [x, y] = u.misto ? [u.misto[0] * w, u.misto[1] * celaVyska] : p;
		mista.set(u.id, [Math.min(w - 57, Math.max(57, x)), Math.min(h - 40, Math.max(30, y))]);
	}
	return { uroven, mista, shluky };
}

/// Kam do shluku vede čára z bodu `od`: doprostřed přivrácené hrany.
/// Bok má přednost, čára pak nevede přes sousední shluky.
export function krajShluku(s, od) {
	const [dx, dy] = [od[0] - s.x, od[1] - s.y];
	if (Math.abs(dx) > s.w / 2) return [s.x + (Math.sign(dx) * s.w) / 2, s.y];
	return [s.x, s.y + (Math.sign(dy) * s.h) / 2];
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
