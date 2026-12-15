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
	/// Dopadlo to dobře? Rozhoduje hostitel: u instalátorů není každý
	/// nenulový kód chyba (3010 = hotovo, jen chce restart).
	ok = $state(false);
	/// Co kód znamená, česky.
	vyznam = $state(null);
	/// Id záznamu v historii (stáhnout výpis).
	zaznam = $state(null);
	/// Uživatel dal Zastavit — konec pak není „chyba", ale přerušení.
	zastavuje = $state(false);
	prerusen = $state(false);
	/// Výstup: { id, druh: 'out'|'in'|'sys'|'cmd', text, chyba }. Raw — řádky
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
	/// Čeho se předvyplněný příkaz týká: install | packages | installs.
	rozsah = 'install';
	/// Předvyplněný úklidový příkaz projektu — nezměněný jde do historie
	/// jako úklid, ne jako ručně psaný příkaz.
	uklid = null;
	fronta = [];
	naplanovano = false;
	/// Pořadí dotazů na příkaz — platí jen odpověď na poslední.
	dotaz = 0;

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

function pridat(k, druh, text, chyba = false) {
	const syrovy = druh === 'in' || druh === 'sys' || druh === 'cmd';
	k.fronta.push({ id: dalsiId++, druh, text: syrovy ? text : vycistit(text), chyba });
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
/// `rozsah`: 'install' = tahle instalace, 'packages' = všechno, co nástroj
/// spravuje, 'installs' = všechny instalace nástroje, které to potřebují.
export async function otevritKonzoli(tool, install, rozsah = 'install') {
	const k = konzoleInstalace(tool, install);
	k.fokus++;
	if (k.bezi) return k;
	k.cil = { ...k.cil, verze: install.version ?? null };
	const stary = k.prikaz?.display ?? null;
	// Příkaz se může zjišťovat dlouho (npm outdated). Když mezitím přijde
	// novější žádost nebo se něco spustí, pozdní odpověď už neplatí.
	const g = ++k.dotaz;
	k.chyba = '';
	k.nacita = true;
	try {
		const p = await invoke('devtool_update_command', {
			toolId: tool.id,
			installKey: install.key,
			scope: rozsah
		});
		if (g !== k.dotaz || k.bezi) return k;
		k.prikaz = p ?? null;
		k.rozsah = rozsah;
		// Předvyplnit, jen když na řádku nic vlastního není.
		if (p && !k.bezi && (!k.vstup.trim() || k.vstup === stary)) k.vstup = p.display;
	} catch (e) {
		if (g !== k.dotaz || k.bezi) return k;
		k.chyba = String(e);
		// Starý předvyplněný příkaz by po chybě vypadal jako ten nový.
		if (k.vstup === stary) k.vstup = '';
		k.prikaz = null;
		k.rozsah = 'install';
	}
	k.nacita = false;
	k.fokus++;
	return k;
}

/// Odpověď na rozdělané zjišťování příkazu se už nepoužije.
function zahoditDotaz(k) {
	k.dotaz++;
	k.nacita = false;
}

/// Konzole instalace (založí ji, když ještě není) — a ukáže ji u nástroje.
function konzoleInstalace(tool, install) {
	const klic = klicNastroje(tool.id, install.key);
	if (!konzole.mapa[klic]) {
		konzole.mapa[klic] = new Konzole(klic, {
			druh: 'tool',
			toolId: tool.id,
			installKey: install.key,
			nazev: tool.name,
			verze: install.version ?? null
		});
	}
	konzole.posledni[tool.id] = klic;
	return konzole.mapa[klic];
}

/// Odinstalace potvrzená v okně: běží v konzoli té instalace, ať je vidět
/// každý řádek. `plan.prikaz` hostitel jen porovná s tím, co si sestaví.
export function odinstalovat(tool, install, plan, { uklidPath, uklidPromennych }) {
	const k = konzoleInstalace(tool, install);
	if (k.bezi) return k;
	// Aktualizační příkaz čekající na řádku už neplatí.
	if (k.prikaz && k.vstup === k.prikaz.display) k.vstup = '';
	k.prikaz = null;
	spustit(
		k,
		null,
		'devtool_uninstall_run',
		{
			toolId: tool.id,
			installKey: install.key,
			prikaz: plan.prikaz,
			uklidPath,
			uklidPromennych
		}
	);
	return k;
}

/// Otevře konzoli projektu (cwd = kořen projektu, určuje hostitel)
/// a předvyplní `text` na vstupní řádek. Nespustí nic — až Enter.
/// `uklid` = předvyplněný text je úklidový příkaz (jen štítek v historii).
export function otevritKonzoliProjektu(projekt, text = '', uklid = false) {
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
	if (text && !k.bezi) {
		k.vstup = text;
		k.uklid = uklid ? text.trim() : null;
	}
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
		// Víc kroků po sobě: hostitel ohlásí každý příkaz zvlášť, až na něj
		// dojde — jeden dlouhý řádek nahoře by jen překážel.
		return spustit(k, k.prikaz.display.includes(' && ') ? null : t, 'devtool_run', {
			toolId: c.toolId,
			installKey: c.installKey,
			display: k.prikaz.display,
			scope: k.rozsah
		});
	}
	const kontext =
		c.druh === 'tool'
			? { toolId: c.toolId, installKey: c.installKey, projectId: null }
			: { toolId: null, installKey: null, projectId: c.projektId };
	return spustit(k, t, 'devtool_run_text', { ...kontext, text: t, cleanup: t === k.uklid });
}

/// `popis` = řádek s příkazem do výstupu; null = ohlásí si ho hostitel.
async function spustit(k, popis, prikaz, args) {
	zahoditDotaz(k);
	k.stav = 'startuje';
	k.chyba = '';
	k.kod = null;
	k.ok = false;
	k.vyznam = null;
	k.zaznam = null;
	k.zastavuje = false;
	k.prerusen = false;
	if (popis) pridat(k, 'cmd', popis);

	// Proces začne psát hned po startu, klidně dřív, než se vrátí id
	// běhu. Události do té doby se odloží a po zjištění id se projdou —
	// jinak by chyběly první řádky (často ty důležité).
	let runId = null;
	const odlozene = [];
	const jeNas = (p) => String(p?.run_id) === String(runId);
	const naVystup = (e) => {
		if (runId == null) return void odlozene.push(['o', e.payload]);
		if (!jeNas(e.payload)) return;
		// stderr není totéž co chyba (git a npm tam píšou i průběh);
		// chybové řádky označuje hostitel.
		const { stream, line, chyba } = e.payload;
		pridat(k, stream === 'cmd' || stream === 'sys' ? stream : 'out', line, !!chyba);
	};
	let odhlasit = [];
	const naKonec = (e) => {
		if (runId == null) return void odlozene.push(['k', e.payload]);
		if (!jeNas(e.payload)) return;
		for (const f of odhlasit) f();
		odhlasit = [];
		dokoncit(k, e.payload);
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

function dokoncit(k, p) {
	const prerusen = k.zastavuje;
	k.stav = 'konec';
	k.runId = null;
	k.kod = p.code ?? null;
	k.ok = !!p.ok;
	k.vyznam = p.vyznam ?? null;
	k.zaznam = p.historie ?? null;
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

/// „Stáhnout záznam": uloží výpis posledního běhu do Stažených souborů.
/// Jméno i složku určuje hostitel.
export async function stahnoutZaznam(k) {
	try {
		pridat(k, 'sys', `záznam uložený: ${await invoke('save_devtool_log', { id: k.zaznam })}`);
	} catch (e) {
		pridat(k, 'sys', `záznam se nepodařilo uložit: ${e}`, true);
	}
}

/// Návratový kód čitelně: kódy Windows (0x8A15…) jsou jako záporné číslo
/// k ničemu — takhle se dají najít. Malá čísla (i -1, -4048 z Node.js)
/// zůstávají, jak jsou; stejně jako `vysledek::zapis_kodu` v hostiteli.
export function zapisKodu(kod) {
	return kod >= -0xffff && kod <= 0xffff
		? String(kod)
		: `0x${(kod >>> 0).toString(16).toUpperCase().padStart(8, '0')}`;
}

/// Vyčistí výstup konzole (proces, historie i vstup zůstávají).
export function vycistitVystup(k) {
	k.fronta = [];
	k.radky = [];
	if (!k.bezi) k.chyba = '';
}
