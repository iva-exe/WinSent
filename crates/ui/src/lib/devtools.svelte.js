// Vývojářské nástroje: pořadí kategorií a konzole.
//
// Konzole žije tady, ne ve stránce. Aktualizace (winget, npm, rustup)
// běží klidně minuty a uživatel mezitím odejde do jiné sekce. Kdyby
// stav patřil stránce, návrat by ukázal prázdný panel, výstup by byl
// pryč a proces čekající na „y/n" by visel bez okna, do kterého se dá
// odpovědět. Zabít ho při odchodu taky nejde — přerušené
// `npm install -g npm@latest` umí rozbít samotné npm.
//
// Konzolí je víc: každý nástroj (instalace) a každý projekt má svou —
// vlastní výstup, vlastní historii, vlastní běžící proces. Drží se
// v mapě podle klíče, takže přepnutí na jiný nástroj ukáže jeho konzoli
// (nebo žádnou) a návrat zpátky ukáže tu původní tak, jak byla.
//
// Posluchače událostí se přitom NEDRŽÍ pořád: přihlásí se těsně před
// spuštěním příkazu a odhlásí, jakmile proces skončí. Bez běžícího
// příkazu modul nic nedělá.
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

/// Kategorie v pořadí, v jakém je ukazuje seznam (kontrakt s hostitelem,
/// devtools.rs). Kategorie, kterou tu neznáme, se přidá na konec pod
/// vlastním id — nový nástroj z hostitele se tak neztratí.
export const KATEGORIE = [
	{ id: 'pm', label: 'Správci balíčků' },
	{ id: 'vcs', label: 'Správa verzí' },
	{ id: 'lang', label: 'Jazyky a běhová prostředí' },
	{ id: 'cpp', label: 'C/C++' },
	{ id: 'ost', label: 'Ostatní' }
];

/// Kolik řádků výstupu konzole drží. Kompilace nebo winget s průběhem
/// vypíšou tisíce řádků; staré začátky už nikdo nečte a WebView by
/// zbytečně kreslilo dlouhý seznam.
const MAX_RADKU = 2000;
/// Kolik příkazů si konzole pamatuje pro šipky nahoru/dolů.
const MAX_HISTORIE = 50;

/// Výška konzole (px) — přetažením horního okraje; pamatuje se.
const KLIC_VYSKY = 'winsent.devkonzole.vyska';
export const VYSKA_MIN = 140;
export const VYSKA_MAX = 900;

function nactiVysku() {
	try {
		const v = Number(localStorage.getItem(KLIC_VYSKY));
		if (v >= VYSKA_MIN && v <= VYSKA_MAX) return v;
	} catch {
		/* bez localStorage výchozí */
	}
	return 300;
}

class Konzole {
	/// Pro co je konzole: { druh: 'tool', toolId, installKey, nazev, verze }
	/// nebo { druh: 'projekt', projektId, nazev, cesta }.
	cil = $state.raw(null);
	/// Aktualizační příkaz od hostitele: { argv, display, cwd, note }.
	/// null = nástroj vlastní příkaz nemá (nebo jde o konzoli projektu).
	prikaz = $state.raw(null);
	/// Ptáme se hostitele na příkaz.
	nacita = $state(false);
	/// Proč se příkaz nepodařilo zjistit nebo spustit.
	chyba = $state('');
	/// ceka | startuje | bezi | konec
	stav = $state('ceka');
	runId = $state(null);
	/// Návratový kód po skončení (null = proces žádný nevrátil).
	kod = $state(null);
	/// Uživatel dal Zastavit — konec pak není „chyba", ale přerušení.
	zastavuje = $state(false);
	prerusen = $state(false);
	/// Výstup: { id, druh: 'out'|'err'|'in'|'sys'|'cmd', text }. Raw — řádky
	/// se po zapsání nemění, hluboká reaktivita by jen stála paměť.
	radky = $state.raw([]);
	/// Text na vstupním řádku (předvyplněný příkaz, nebo co uživatel píše).
	vstup = $state('');
	/// Zvýší se, když má vstup dostat kurzor (otevření, předvyplnění).
	fokus = $state(0);
	/// Spuštěné příkazy (nejnovější na konci) pro šipky.
	historie = [];
	/// Zavřít, jakmile zastavený proces opravdu skončí.
	zavritPoKonci = false;
	/// Předvyplněný příkaz je „Aktualizovat vše“ (hostitel ho skládá zvlášť).
	vse = false;
	fronta = [];
	naplanovano = false;

	constructor(klic, cil) {
		this.klic = klic;
		this.cil = cil;
	}

	get bezi() {
		return this.stav === 'startuje' || this.stav === 'bezi';
	}
}

class Konzole_ {
	/// klíč → Konzole
	mapa = $state({});
	/// toolId → klíč konzole, která se u nástroje naposledy otevřela.
	posledni = $state({});
	vyska = $state(nactiVysku());
	/// Nástroje, v jejichž konzoli doběhl příkaz (jakýkoli, i neúspěšný
	/// nebo zastavený) — stránka je má znovu najít a ověřit. Seznam, ne
	/// zpětné volání: stránka v tu chvíli nemusí být otevřená a obnoví je,
	/// až se na ni uživatel vrátí.
	obnovit = $state.raw([]);
}

export const konzole = new Konzole_();

export const klicNastroje = (toolId, installKey) => `tool:${toolId}\u0000${installKey}`;
export const klicProjektu = (id) => `projekt:${id}`;

/// Konzole, která patří k nástroji (ta naposledy otevřená), nebo null.
export function konzoleNastroje(toolId) {
	const k = konzole.posledni[toolId];
	return (k && konzole.mapa[k]) || null;
}

export function konzoleProjektu(id) {
	return konzole.mapa[klicProjektu(id)] ?? null;
}

/// Běží teď nějaký příkaz v kterékoli konzoli?
export function nejakaBezi() {
	return Object.values(konzole.mapa).some((k) => k.bezi);
}

export function ulozitVysku(v) {
	const h = Math.round(Math.min(VYSKA_MAX, Math.max(VYSKA_MIN, v)));
	konzole.vyska = h;
	try {
		localStorage.setItem(KLIC_VYSKY, String(h));
	} catch {
		/* jen se nezapamatuje */
	}
}

let dalsiId = 0;

// Escape sekvence (barvy, mazání řádku) by hostitel měl odstranit sám;
// tohle je pojistka, ať se v konzoli neobjeví „[32m".
const ANSI = /\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07]*\x07/g;

function vycistit(text) {
	let t = String(text ?? '').replace(ANSI, '');
	// Průběh (winget, pip) přepisuje řádek přes \r. Terminál by ukázal
	// jen poslední stav, tak i my.
	const r = t.lastIndexOf('\r', t.length - 2);
	if (r >= 0) t = t.slice(r + 1);
	return t.replace(/\r$/, '');
}

// Řádky čekající na vykreslení. Výstup chodí po stovkách řádků za
// sekundu; překreslovat po každém by zatížilo okno víc než samotný
// příkaz. Vypisuje se jednou za snímek — a když je okno skryté,
// requestAnimationFrame stojí a nic se nekreslí vůbec.
function vypsat(k) {
	k.naplanovano = false;
	if (!k.fronta.length) return;
	const nove = k.radky.concat(k.fronta);
	k.fronta = [];
	k.radky = nove.length > MAX_RADKU ? nove.slice(-MAX_RADKU) : nove;
}

function pridat(k, druh, text) {
	const syrovy = druh === 'in' || druh === 'sys' || druh === 'cmd';
	k.fronta.push({ id: dalsiId++, druh, text: syrovy ? text : vycistit(text) });
	// Při skrytém okně snímky nechodí a fronta by rostla bez konce.
	if (k.fronta.length > MAX_RADKU) k.fronta.splice(0, k.fronta.length - MAX_RADKU);
	if (!k.naplanovano) {
		k.naplanovano = true;
		requestAnimationFrame(() => vypsat(k));
	}
}

/// Otevře (nebo ukáže) konzoli instalace nástroje s aktualizačním
/// příkazem na vstupním řádku. Příkaz skládá hostitel z pevného seznamu;
/// spustí se až Enterem. Běžící konzole se jen ukáže, nic se nemaže.
/// `vse` = „Aktualizovat vše“ (jeden příkaz na všechno, co nástroj spravuje).
export async function otevritKonzoli(tool, install, vse = false) {
	const klic = klicNastroje(tool.id, install.key);
	let k = konzole.mapa[klic];
	if (!k) {
		k = new Konzole(klic, {
			druh: 'tool',
			toolId: tool.id,
			installKey: install.key,
			nazev: tool.name,
			verze: install.version ?? null
		});
		konzole.mapa[klic] = k;
	}
	konzole.posledni[tool.id] = klic;
	k.fokus++;
	if (k.bezi) return k;
	k.cil = { ...k.cil, verze: install.version ?? null };
	const stary = k.prikaz?.display ?? null;
	k.chyba = '';
	k.nacita = true;
	try {
		const p = await invoke('devtool_update_command', {
			toolId: tool.id,
			installKey: install.key,
			all: vse
		});
		k.prikaz = p ?? null;
		k.vse = !!p && vse;
		// Předvyplnit, jen když na řádku nic vlastního není.
		if (p && !k.bezi && (!k.vstup.trim() || k.vstup === stary)) k.vstup = p.display;
	} catch (e) {
		k.chyba = String(e);
		// Starý předvyplněný příkaz by po chybě vypadal jako ten nový.
		if (k.vstup === stary) k.vstup = '';
		k.prikaz = null;
		k.vse = false;
	}
	k.nacita = false;
	k.fokus++;
	return k;
}

/// Otevře konzoli projektu (cwd = kořen projektu, určuje hostitel)
/// a předvyplní `text` na vstupní řádek. Nespustí nic — až Enter.
export function otevritKonzoliProjektu(projekt, text = '') {
	const klic = klicProjektu(projekt.id);
	let k = konzole.mapa[klic];
	if (!k) {
		k = new Konzole(klic, {
			druh: 'projekt',
			projektId: projekt.id,
			nazev: projekt.name,
			cesta: projekt.path
		});
		konzole.mapa[klic] = k;
	}
	if (text && !k.bezi) k.vstup = text;
	k.fokus++;
	return k;
}

/// Enter na vstupním řádku. Za běhu jde text na stdin procesu (odpověď
/// na „Continue? [Y/n]"). Jinak se řádek spustí: nezměněný předvyplněný
/// příkaz cestou povoleného seznamu (hostitel si ho sestaví sám a jen
/// porovná se zobrazeným), cokoli jiného jako příkaz napsaný do
/// terminálu (cmd.exe pod účtem uživatele).
export async function odeslat(k) {
	const text = k.vstup;
	if (k.stav === 'startuje') return;
	if (k.stav === 'bezi') {
		k.vstup = '';
		pridat(k, 'in', text);
		try {
			await invoke('devtool_stdin', { runId: k.runId, text });
		} catch (e) {
			pridat(k, 'sys', `vstup se nepodařilo poslat: ${e}`);
		}
		return;
	}
	const t = text.trim();
	if (!t) return;
	k.vstup = '';
	if (k.historie.at(-1) !== t) {
		k.historie.push(t);
		if (k.historie.length > MAX_HISTORIE) k.historie.shift();
	}
	const c = k.cil;
	if (c.druh === 'tool' && k.prikaz && t === k.prikaz.display) {
		return spustit(k, t, 'devtool_run', {
			toolId: c.toolId,
			installKey: c.installKey,
			display: k.prikaz.display,
			all: k.vse
		});
	}
	const kontext =
		c.druh === 'tool'
			? { toolId: c.toolId, installKey: c.installKey, projectId: null }
			: { toolId: null, installKey: null, projectId: c.projektId };
	return spustit(k, t, 'devtool_run_text', { ...kontext, text: t });
}

async function spustit(k, popis, prikaz, args) {
	k.stav = 'startuje';
	k.chyba = '';
	k.kod = null;
	k.zastavuje = false;
	k.prerusen = false;
	pridat(k, 'cmd', popis);

	// Proces začne psát hned po startu, klidně dřív, než se vrátí id
	// běhu. Události do té doby se odloží a po zjištění id se projdou —
	// jinak by chyběly první řádky (často ty důležité).
	let runId = null;
	const odlozene = [];
	const jeNas = (p) => String(p?.run_id) === String(runId);
	const naVystup = (e) => {
		if (runId == null) return void odlozene.push(['o', e.payload]);
		if (!jeNas(e.payload)) return;
		pridat(k, e.payload.stream === 'err' ? 'err' : 'out', e.payload.line);
	};
	let odhlasit = [];
	const naKonec = (e) => {
		if (runId == null) return void odlozene.push(['k', e.payload]);
		if (!jeNas(e.payload)) return;
		for (const f of odhlasit) f();
		odhlasit = [];
		dokoncit(k, e.payload.code ?? null);
	};

	try {
		odhlasit = await Promise.all([
			listen('devtool-output', naVystup),
			listen('devtool-exit', naKonec)
		]);
	} catch (e) {
		for (const f of odhlasit) f();
		k.stav = 'konec';
		k.chyba = `konzoli nejde připojit: ${e}`;
		vypsat(k);
		return;
	}

	try {
		runId = await invoke(prikaz, args);
	} catch (e) {
		for (const f of odhlasit) f();
		k.stav = 'konec';
		k.chyba = String(e);
		vypsat(k);
		k.fokus++;
		return;
	}
	k.runId = runId;
	k.stav = 'bezi';
	k.fokus++;
	for (const [druh, p] of odlozene) (druh === 'o' ? naVystup : naKonec)({ payload: p });
}

function dokoncit(k, kod) {
	const prerusen = k.zastavuje;
	k.stav = 'konec';
	k.runId = null;
	k.kod = kod;
	k.zastavuje = false;
	// Zastavení zůstane vidět ve stavovém řádku a nesmí vypadat jako
	// úspěch, ani když proces vrátil 0.
	k.prerusen = prerusen;
	vypsat(k);
	// Po každém příkazu v konzoli nástroje (i po chybě: `rustup update`
	// umí skončit nenulou až po instalaci) má hostitel nástroj najít
	// a ověřit znovu — jinak by detail ukazoval stav z doby před ním.
	const t = k.cil?.druh === 'tool' ? k.cil.toolId : null;
	if (t && !konzole.obnovit.includes(t)) konzole.obnovit = [...konzole.obnovit, t];
	if (k.zavritPoKonci) zavritHned(k);
	else k.fokus++;
}

/// Ukončí běžící příkaz i s procesy, které pustil (Ctrl+C, Zastavit).
/// Stav se přepne až s událostí o konci — do té doby proces pořád může
/// něco dopisovat.
export async function zastavit(k) {
	if (k.stav !== 'bezi' || k.zastavuje) return;
	k.zastavuje = true;
	try {
		await invoke('devtool_stop', { runId: k.runId });
	} catch (e) {
		k.zastavuje = false;
		pridat(k, 'sys', `zastavit se nepodařilo: ${e}`);
	}
}

function zavritHned(k) {
	delete konzole.mapa[k.klic];
	for (const [t, kl] of Object.entries(konzole.posledni)) {
		if (kl === k.klic) delete konzole.posledni[t];
	}
}

/// Zavře konzoli (křížek). Běžící proces se nejdřív zastaví — zavřít
/// ho a nechat běžet bez okna, do kterého se dá odpovědět, nejde.
/// Ptát se uživatele má komponenta; tady už je rozhodnuto.
export function zavritKonzoli(k) {
	if (!k) return;
	if (k.stav === 'startuje') return;
	if (k.stav === 'bezi') {
		k.zavritPoKonci = true;
		zastavit(k);
		return;
	}
	zavritHned(k);
}

/// Vyčistí výstup konzole (proces, historie i vstup zůstávají).
export function vycistitVystup(k) {
	k.fronta = [];
	k.radky = [];
	if (!k.bezi) k.chyba = '';
}
