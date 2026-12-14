// Vývojářské nástroje: pořadí kategorií a stav konzole s aktualizací.
//
// Konzole žije tady, ne ve stránce. Aktualizace (winget, npm, rustup)
// běží klidně minuty a uživatel mezitím odejde do jiné sekce. Kdyby
// stav patřil stránce, návrat by ukázal prázdný panel, výstup by byl
// pryč a proces čekající na „y/n" by visel bez okna, do kterého se dá
// odpovědět. Zabít ho při odchodu taky nejde — přerušené
// `npm install -g npm@latest` umí rozbít samotné npm.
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

class Konzole {
	/// Pro co je konzole otevřená: { toolId, installKey, nazev, verze }.
	/// null = zavřená.
	cil = $state.raw(null);
	/// Příkaz od hostitele: { argv, display, cwd, note }. null = nástroj
	/// vlastní aktualizační příkaz nemá (aktualizuje ho jeho instalátor).
	prikaz = $state.raw(null);
	/// Ptáme se hostitele na příkaz.
	nacita = $state(false);
	/// Proč se příkaz nepodařilo zjistit nebo spustit.
	chyba = $state('');
	/// ceka (příkaz připravený) | startuje | bezi | konec
	stav = $state('ceka');
	runId = $state(null);
	/// Návratový kód po skončení (null = proces žádný nevrátil).
	kod = $state(null);
	/// Uživatel klikl na Zastavit — konec pak není „chyba", ale přerušení.
	zastavuje = $state(false);
	/// Poslední běh skončil zastavením od uživatele.
	prerusen = $state(false);
	/// Výstup: { id, druh: 'out'|'err'|'in'|'sys', text }. Raw — řádky se
	/// po zapsání nemění, hluboká reaktivita by jen stála paměť.
	radky = $state.raw([]);
	/// Aktualizace doběhla v pořádku — stránka má nástroje přeskenovat.
	/// Příznak, ne zpětné volání: stránka v tu chvíli nemusí být otevřená
	/// a přeskenuje, až se na ni uživatel vrátí.
	obnovit = $state(false);

	get bezi() {
		return this.stav === 'startuje' || this.stav === 'bezi';
	}
}

export const konzole = new Konzole();

let dalsiId = 0;
// Řádky čekající na vykreslení. Výstup chodí po stovkách řádků za
// sekundu; překreslovat po každém by zatížilo okno víc než samotný
// příkaz. Vypisuje se jednou za snímek — a když je okno skryté,
// requestAnimationFrame stojí a nic se nekreslí vůbec.
let fronta = [];
let naplanovano = false;

// Escape sekvence (barvy, mazání řádku) by hostitel měl odstranit sám;
// tohle je pojistka, ať se v konzoli neobjeví „[32m".
const ANSI = /\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07]*\x07/g;

function vycistit(text) {
	let t = String(text ?? '').replace(ANSI, '');
	// Průběh (winget, pip) přepisuje řádek přes \r. Terminál by ukázal
	// jen poslední stav, tak i my — jinak by řádek nesl všechny mezistavy
	// za sebou.
	const r = t.lastIndexOf('\r', t.length - 2);
	if (r >= 0) t = t.slice(r + 1);
	return t.replace(/\r$/, '');
}

function vypsat() {
	naplanovano = false;
	if (!fronta.length) return;
	const nove = konzole.radky.concat(fronta);
	fronta = [];
	konzole.radky = nove.length > MAX_RADKU ? nove.slice(-MAX_RADKU) : nove;
}

function pridat(druh, text) {
	fronta.push({ id: dalsiId++, druh, text: druh === 'in' || druh === 'sys' ? text : vycistit(text) });
	// Při skrytém okně snímky nechodí a fronta by rostla bez konce.
	if (fronta.length > MAX_RADKU) fronta.splice(0, fronta.length - MAX_RADKU);
	if (!naplanovano) {
		naplanovano = true;
		requestAnimationFrame(vypsat);
	}
}

/// Otevře konzoli s aktualizačním příkazem pro jednu instalaci. Příkaz
/// skládá hostitel z pevného seznamu — UI ho jen ukazuje, nikdy ho
/// neposílá zpátky. Vrací false, když zrovna něco běží (jeden příkaz
/// naráz).
export async function otevritKonzoli(tool, install) {
	if (konzole.bezi) return false;
	const cil = {
		toolId: tool.id,
		installKey: install.key,
		nazev: tool.name,
		verze: install.version ?? null
	};
	konzole.cil = cil;
	konzole.prikaz = null;
	konzole.chyba = '';
	konzole.stav = 'ceka';
	konzole.runId = null;
	konzole.kod = null;
	konzole.zastavuje = false;
	konzole.prerusen = false;
	fronta = [];
	konzole.radky = [];
	konzole.nacita = true;
	try {
		const p = await invoke('devtool_update_command', {
			toolId: cil.toolId,
			installKey: cil.installKey
		});
		// Mezitím se mohla otevřít konzole pro jinou instalaci.
		if (konzole.cil === cil) konzole.prikaz = p ?? null;
	} catch (e) {
		if (konzole.cil === cil) konzole.chyba = String(e);
	}
	if (konzole.cil === cil) konzole.nacita = false;
	return true;
}

/// Spustí připravený příkaz. Hostitel si ho podle nástroje a instalace
/// sestaví znovu sám — z UI nejde žádný text příkazu.
export async function spustit() {
	const cil = konzole.cil;
	if (!cil || !konzole.prikaz || konzole.bezi) return;
	konzole.stav = 'startuje';
	konzole.chyba = '';
	konzole.kod = null;
	konzole.zastavuje = false;
	konzole.prerusen = false;
	fronta = [];
	konzole.radky = [];
	pridat('sys', `> ${konzole.prikaz.display}`);

	// Proces začne psát hned po startu, klidně dřív, než se vrátí
	// devtool_run s jeho id. Události do té doby se odloží a po zjištění
	// id se projdou — jinak by chyběly první řádky (často ty důležité).
	let runId = null;
	const odlozene = [];
	const jeNas = (p) => String(p?.run_id) === String(runId);
	const naVystup = (e) => {
		if (runId == null) return void odlozene.push(['o', e.payload]);
		if (!jeNas(e.payload)) return;
		pridat(e.payload.stream === 'err' ? 'err' : 'out', e.payload.line);
	};
	let odhlasit = [];
	const naKonec = (e) => {
		if (runId == null) return void odlozene.push(['k', e.payload]);
		if (!jeNas(e.payload)) return;
		for (const f of odhlasit) f();
		odhlasit = [];
		dokoncit(e.payload.code ?? null);
	};

	try {
		odhlasit = await Promise.all([
			listen('devtool-output', naVystup),
			listen('devtool-exit', naKonec)
		]);
	} catch (e) {
		for (const f of odhlasit) f();
		konzole.stav = 'konec';
		konzole.chyba = `konzoli nejde připojit: ${e}`;
		vypsat();
		return;
	}

	try {
		runId = await invoke('devtool_run', { toolId: cil.toolId, installKey: cil.installKey });
	} catch (e) {
		for (const f of odhlasit) f();
		konzole.stav = 'konec';
		konzole.chyba = String(e);
		vypsat();
		return;
	}
	konzole.runId = runId;
	konzole.stav = 'bezi';
	for (const [druh, p] of odlozene) (druh === 'o' ? naVystup : naKonec)({ payload: p });
}

function dokoncit(kod) {
	const prerusen = konzole.zastavuje;
	konzole.stav = 'konec';
	konzole.runId = null;
	konzole.kod = kod;
	konzole.zastavuje = false;
	// Zastavení zůstane vidět ve stavovém řádku a nesmí vypadat jako
	// úspěch, ani když proces vrátil 0.
	konzole.prerusen = prerusen;
	vypsat();
	if (kod === 0 && !prerusen) konzole.obnovit = true;
}

/// Pošle řádek na vstup běžícího příkazu (odpověď na „Continue? [y/n]").
export async function poslat(text) {
	if (konzole.stav !== 'bezi') return;
	pridat('in', text);
	try {
		await invoke('devtool_stdin', { runId: konzole.runId, text });
	} catch (e) {
		pridat('sys', `vstup se nepodařilo poslat: ${e}`);
	}
}

/// Ukončí běžící příkaz i s procesy, které pustil. Stav se přepne až
/// s událostí o konci — do té doby proces pořád může něco dopisovat.
export async function zastavit() {
	if (konzole.stav !== 'bezi' || konzole.zastavuje) return;
	konzole.zastavuje = true;
	try {
		await invoke('devtool_stop', { runId: konzole.runId });
	} catch (e) {
		konzole.zastavuje = false;
		pridat('sys', `zastavit se nepodařilo: ${e}`);
	}
}

/// Zavře konzoli. Za běhu nejde — nejdřív Zastavit, ať nezůstane
/// proces, ke kterému už nevede žádné okno.
export function zavritKonzoli() {
	if (konzole.bezi) return;
	konzole.cil = null;
	konzole.prikaz = null;
	konzole.chyba = '';
	konzole.stav = 'ceka';
	konzole.kod = null;
	fronta = [];
	konzole.radky = [];
}
