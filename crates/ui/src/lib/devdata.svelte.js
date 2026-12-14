// Dev tools: data podstránek Projekty, Knihovny a Systémové knihovny
// a ikony nástrojů.
//
// Stav žije v modulu, ne v komponentě: přepnutí záložky nebo odchod do
// jiné sekce komponentu zahodí, a bez téhle paměti by se po návratu
// všechno ptalo hostitele znovu (projekty = desítky dotazů do indexu
// a git status každého repozitáře). Hostitel si výsledky drží taky;
// tady jde o to, aby se ani nevolal.
//
// Nic se tu nespouští samo. Načítá se jen z otevřené stránky (při
// otevření záložky a na tlačítko) a jen když je okno vidět — viz
// `kdyzViditelne`. Žádné intervaly.
import { invoke } from '@tauri-apps/api/core';
import { Package, GitBranch, Code, Cpu, Box } from 'lucide-svelte';

/// Podstránky v pořadí záložek.
export const ZALOZKY = [
	{ id: 'nastroje', label: 'Nástroje' },
	{ id: 'projekty', label: 'Projekty' },
	{ id: 'knihovny', label: 'Knihovny' },
	{ id: 'system', label: 'Systémové knihovny' },
	{ id: 'prostredi', label: 'Prostředí' }
];

class Stranka {
	/// Vybraná záložka — přežije odchod ze sekce a návrat.
	zalozka = $state('nastroje');
}
export const stranka = new Stranka();

/// Spustí `fn` hned, je-li okno vidět; jinak až se ukáže. Automatické
/// načítání (otevření záložky) tak nikdy neběží za skrytým oknem — po
/// minimalizaci by nikdo výsledek nečetl a sken by jen bral disk.
export function kdyzViditelne(fn) {
	if (typeof document === 'undefined' || !document.hidden) return void fn();
	const h = () => {
		if (document.hidden) return;
		document.removeEventListener('visibilitychange', h);
		fn();
	};
	document.addEventListener('visibilitychange', h);
}

// ───────────────────────────── ikony ─────────────────────────────

/// Ikona kategorie, když nástroj vlastní ikonu nemá (skripty .cmd,
/// zástupci ze Storu). Žádné přibalené logo — jen ikony z lucide.
export const IKONA_KATEGORIE = { pm: Package, vcs: GitBranch, lang: Code, cpp: Cpu, ost: Box };

/// Kategorie nástrojů, které se objevují i mimo seznam nástrojů
/// (typy projektů, správci knihoven) — kvůli záložní ikoně.
export const KATEGORIE_NASTROJE = {
	winget: 'pm',
	scoop: 'pm',
	choco: 'pm',
	npm: 'pm',
	pnpm: 'pm',
	yarn: 'pm',
	pip: 'pm',
	pipx: 'pm',
	rustup: 'pm',
	cargo: 'pm',
	vcpkg: 'pm',
	git: 'vcs',
	gh: 'vcs',
	node: 'lang',
	python: 'lang',
	java: 'lang',
	rust: 'lang',
	dotnet: 'lang',
	go: 'lang',
	bun: 'lang',
	deno: 'lang',
	msvc: 'cpp',
	llvm: 'cpp',
	mingw: 'cpp',
	cmake: 'cpp',
	ninja: 'cpp',
	docker: 'ost',
	wsl: 'ost'
};

/// toolId → data URL (null = nástroj ikonu nemá). Čte se v šabloně.
export const ikonyNastroju = $state({});
const pokusy = new Map();

function naUrl(icon) {
	const c = document.createElement('canvas');
	c.width = icon.w;
	c.height = icon.h;
	c.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(icon.rgba), icon.w, icon.h), 0, 0);
	return c.toDataURL();
}

/// Zajistí ikonu nástroje. Hostitel ji bere z výsledku detekce; dokud
/// detekce neproběhla, vrátí null — proto dva pokusy, ne jeden.
export async function chciIkonuNastroje(toolId) {
	if (!toolId || ikonyNastroju[toolId]) return;
	const n = pokusy.get(toolId) ?? 0;
	if (n >= 2) return;
	pokusy.set(toolId, n + 1);
	try {
		const icon = await invoke('query_devtool_icon', { toolId });
		if (icon) {
			ikonyNastroju[toolId] = naUrl(icon);
			pokusy.set(toolId, 99);
		}
	} catch {
		/* zkusí se při dalším vykreslení */
	}
}

/// Po novém hledání nástrojů smí ikony, které nevyšly, zkusit znovu.
export function ikonyZnovu() {
	for (const [k, v] of pokusy) if (v < 99) pokusy.delete(k);
}

// ───────────────────────────── projekty ─────────────────────────────

/// Typy projektů (kontrakt s hostitelem, devtools/projekty.rs): popisek
/// a nástroj, jehož ikonu typ nese.
export const STACKY = {
	rust: { label: 'Rust', tool: 'rust' },
	node: { label: 'Node.js', tool: 'node' },
	npm: { label: 'npm', tool: 'npm' },
	pnpm: { label: 'pnpm', tool: 'pnpm' },
	yarn: { label: 'Yarn', tool: 'yarn' },
	bun: { label: 'Bun', tool: 'bun' },
	deno: { label: 'Deno', tool: 'deno' },
	maven: { label: 'Maven', tool: 'java' },
	gradle: { label: 'Gradle', tool: 'java' },
	python: { label: 'Python', tool: 'python' },
	dotnet: { label: '.NET', tool: 'dotnet' },
	go: { label: 'Go', tool: 'go' },
	cmake: { label: 'CMake', tool: 'cmake' },
	vs: { label: 'Visual Studio', tool: 'msvc' },
	docker: { label: 'Docker', tool: 'docker' }
};

class Projekty {
	dto = $state.raw(null);
	nacita = $state(false);
	chyba = $state('');
	filter = $state('');
	/// Filtr seznamu: vse | zmeny (neuložené změny) | napred (neodeslané
	/// commity) | bezgitu
	rezim = $state('vse');
	vybrany = $state(null);
	/// id → detail (git, graf). Raw — mění se jen celé.
	detaily = $state.raw(new Map());
	/// Id projektu, jehož detail se právě načítá.
	nacitaDetail = $state(null);
	chybaDetailu = $state('');
}
export const projekty = new Projekty();

/// Obsah složek stromu: `${projekt}|${uzel}` → odpověď hostitele.
/// Rozbalená složka se po zavření a otevření nečte znovu.
const slozky = new Map();

export async function nacistProjekty(force = false) {
	if (projekty.nacita) return;
	if (projekty.dto && !force) return;
	projekty.nacita = true;
	try {
		const d = await invoke('query_dev_projects', { force });
		projekty.dto = d;
		projekty.chyba = '';
		if (force) {
			projekty.detaily = new Map();
			slozky.clear();
		}
	} catch (e) {
		if (!projekty.dto) projekty.chyba = String(e);
	}
	projekty.nacita = false;
}

export async function nacistDetail(id, force = false) {
	if (!id || (!force && projekty.detaily.has(id))) return;
	projekty.nacitaDetail = id;
	projekty.chybaDetailu = '';
	try {
		const d = await invoke('query_dev_project', { id, force });
		// Strom se po novém detailu vykreslí znovu (klíč je čas načtení);
		// jeho složky se musí přečíst čerstvě, ne z paměti.
		if (force) for (const k of [...slozky.keys()]) if (k.startsWith(`${id}|`)) slozky.delete(k);
		const m = new Map(projekty.detaily);
		m.set(id, d);
		projekty.detaily = m;
		// Hostitel souhrn v seznamu srovnal s detailem — převzít ho.
		if (projekty.dto && d.git) {
			projekty.dto = {
				...projekty.dto,
				projects: projekty.dto.projects.map((p) => (p.id === id ? { ...p, git: d.git.status } : p))
			};
		}
	} catch (e) {
		if (projekty.nacitaDetail === id) projekty.chybaDetailu = String(e);
	}
	if (projekty.nacitaDetail === id) projekty.nacitaDetail = null;
}

/// Obsah složky projektu. `uzel` = id složky z dřívější odpovědi
/// (null = kořen) — cestu UI nikdy neposílá.
export async function nacistSlozku(id, uzel = null) {
	const k = `${id}|${uzel ?? ''}`;
	if (slozky.has(k)) return slozky.get(k);
	const d = await invoke('query_dev_project_tree', { id, node: uzel });
	slozky.set(k, d);
	return d;
}

/// Stav souboru v gitu (kód z hostitele) → barva a popis. Barvy jako
/// v editorech: změna jantarová, nový zelený, smazaný a konflikt
/// červený, nesledovaný modrý.
export const STAV_BARVA = {
	M: 'var(--warn)',
	A: 'var(--ok)',
	D: 'var(--danger)',
	R: 'var(--net-up)',
	U: 'var(--danger)',
	'?': 'var(--net-down)'
};
export const STAV_POPIS = {
	M: 'změněno',
	A: 'přidáno',
	D: 'smazáno',
	R: 'přejmenováno',
	U: 'konflikt',
	'?': 'nesledováno gitem'
};

/// Projekty, které nástroj používají (blok „kde se používá“).
export function projektyNastroje(toolId) {
	return (projekty.dto?.projects ?? []).filter((p) => p.tools?.includes(toolId));
}

// ─────────────────────── moduly a zdraví projektu ───────────────────────
//
// Moduly = závislosti, které projekt sám deklaruje (package.json,
// Cargo.toml, requirements.txt…), s nainstalovanými verzemi. Hostitel je
// čte ze souborů až při otevření projektu. Zdraví (audit, zastaralé
// balíčky, velikost složek se závislostmi) jen na kliknutí — audit
// a outdated jdou na internet.

class ProjektModuly {
	/// id projektu → odpověď hostitele (manifesty a závislosti).
	mapa = $state.raw(new Map());
	/// Id projektu, jehož moduly se právě čtou.
	nacita = $state(null);
	chyba = $state('');
	/// id → { audit?, outdated?, sizes? } — výsledky akcí na kliknutí.
	zdravi = $state.raw(new Map());
	/// id → { audit?, outdated?, sizes? } — proč akce selhala.
	chyby = $state.raw(new Map());
	/// Běžící akce: `${id}|audit`, `${id}|outdated`, `${id}|sizes`.
	bezi = $state.raw(new Set());
	/// Čas hledání projektů, ke kterému paměť patří.
	sken = 0;
}
export const moduly = new ProjektModuly();

/// Po novém hledání projektů (Obnovit) patří paměť starému stavu.
function hlidatSken() {
	const ts = projekty.dto?.scanned_ts ?? 0;
	if (ts === moduly.sken) return;
	moduly.sken = ts;
	moduly.mapa = new Map();
	moduly.zdravi = new Map();
	moduly.chyby = new Map();
}

export async function nacistModuly(id, force = false) {
	if (!id) return;
	hlidatSken();
	if (moduly.nacita === id || (!force && moduly.mapa.has(id))) return;
	moduly.nacita = id;
	moduly.chyba = '';
	try {
		const d = await invoke('query_dev_project_modules', { id, force });
		const m = new Map(moduly.mapa);
		m.set(id, d);
		moduly.mapa = m;
	} catch (e) {
		if (moduly.nacita === id) moduly.chyba = String(e);
	}
	if (moduly.nacita === id) moduly.nacita = null;
}

const ZDRAVI_PRIKAZ = {
	audit: 'check_dev_project_audit',
	outdated: 'check_dev_project_outdated',
	sizes: 'query_dev_project_sizes'
};

/// Jedna akce zdraví projektu (`audit` | `outdated` | `sizes`) — jen na kliknutí.
export async function zdraviProjektu(id, co) {
	const k = `${id}|${co}`;
	if (!id || moduly.bezi.has(k)) return;
	hlidatSken();
	moduly.bezi = new Set([...moduly.bezi, k]);
	const nastav = (mapa, hodnota) => {
		const m = new Map(mapa);
		m.set(id, { ...(m.get(id) ?? {}), [co]: hodnota });
		return m;
	};
	try {
		const r = await invoke(ZDRAVI_PRIKAZ[co], { id });
		moduly.zdravi = nastav(moduly.zdravi, r);
		moduly.chyby = nastav(moduly.chyby, null);
	} catch (e) {
		moduly.chyby = nastav(moduly.chyby, String(e));
	}
	const n = new Set(moduly.bezi);
	n.delete(k);
	moduly.bezi = n;
}

/// Stav deklarované závislosti (kód z hostitele) → popis a barva.
export const STAV_MODULU = {
	ok: { text: '', c: '' },
	local: { text: 'místní', c: '' },
	missing: { text: 'nenainstalováno', c: 'warn' },
	mismatch: { text: 'nesedí s požadavkem', c: 'warn' },
	unknown: { text: 'nezjištěno', c: 'faint' }
};

// Knihovny → Ve projektech: frameworky napříč místními projekty.
class Frameworky {
	dto = $state.raw(null);
	nacita = $state(false);
	chyba = $state('');
	sken = 0;
}
export const frameworky = new Frameworky();

export async function nacistFrameworky(force = false) {
	if (frameworky.nacita) return;
	const ts = projekty.dto?.scanned_ts ?? 0;
	if (frameworky.dto && !force && ts === frameworky.sken) return;
	frameworky.nacita = true;
	try {
		frameworky.dto = await invoke('query_dev_project_frameworks', { force });
		frameworky.sken = ts;
		frameworky.chyba = '';
	} catch (e) {
		if (!frameworky.dto) frameworky.chyba = String(e);
	}
	frameworky.nacita = false;
}

// ─────────────────── přehled gitu, akce projektu ───────────────────

/// Pseudo-položka seznamu projektů: přehled gitu přes všechny repozitáře.
export const PREHLED_GITU = '__prehled-gitu';

class GitPrehled {
	dto = $state.raw(null);
	nacita = $state(false);
	chyba = $state('');
}
export const gitPrehled = new GitPrehled();

/// Přehled gitu (`git for-each-ref` v každém repozitáři) — jen na
/// otevření přehledu a na tlačítko, nikdy sám.
export async function nacistGitPrehled(force = false) {
	if (gitPrehled.nacita) return;
	if (gitPrehled.dto && !force) return;
	gitPrehled.nacita = true;
	try {
		gitPrehled.dto = await invoke('query_dev_git_overview', { force });
		gitPrehled.chyba = '';
	} catch (e) {
		gitPrehled.chyba = String(e);
	}
	gitPrehled.nacita = false;
}

/// id projektu → { code, terminal, remote } (co jde otevřít).
export const akceProjektu = $state({});

export async function nacistAkce(id) {
	if (!id || akceProjektu[id]) return;
	try {
		akceProjektu[id] = await invoke('query_dev_project_actions', { id });
	} catch {
		/* tlačítka se jen neukážou */
	}
}

/// Otevře projekt ve VS Code / terminálu / na webu repozitáře. Jen na
/// kliknutí; co a čím se otevře, určuje hostitel.
export async function otevritProjektV(id, action) {
	await invoke('dev_project_open', { id, action });
}

// ───────────────────────────── prostředí ─────────────────────────────

class ProstrediStav {
	dto = $state.raw(null);
	nacita = $state(false);
	chyba = $state('');
	filter = $state('');
	/// Vybraná položka: `path:<pos>` | `var:<jméno>:<scope>`
	vybrana = $state(null);
	/// vse | problemy
	rezim = $state('vse');
}
export const prostredi = new ProstrediStav();

export async function nacistProstredi(force = false) {
	if (prostredi.nacita) return;
	if (prostredi.dto && !force) return;
	prostredi.nacita = true;
	try {
		prostredi.dto = await invoke('query_dev_environment');
		prostredi.chyba = '';
	} catch (e) {
		if (!prostredi.dto) prostredi.chyba = String(e);
	}
	prostredi.nacita = false;
}

// ───────────────────────────── knihovny ─────────────────────────────

class Knihovny {
	dto = $state.raw(null);
	nacita = $state(false);
	chyba = $state('');
	filter = $state('');
	/// Filtr seznamu: vse | zastarale | pm | cache
	rezim = $state('vse');
	vybrany = $state(null);
	/// id mezipaměti → { bytes, files, truncated }
	velikosti = $state.raw(new Map());
	nacitaVelikosti = $state(false);
	/// Id správců, u kterých právě běží „Zjistit novější verze“.
	kontroluje = $state.raw(new Set());
}
export const knihovny = new Knihovny();

export async function nacistKnihovny(force = false) {
	if (knihovny.nacita) return;
	if (knihovny.dto && !force) return;
	knihovny.nacita = true;
	try {
		knihovny.dto = await invoke('query_dev_libraries', { force });
		knihovny.chyba = '';
	} catch (e) {
		if (!knihovny.dto) knihovny.chyba = String(e);
	}
	knihovny.nacita = false;
}

export async function nacistVelikosti(force = false) {
	if (knihovny.nacitaVelikosti) return;
	if (knihovny.velikosti.size && !force) return;
	knihovny.nacitaVelikosti = true;
	try {
		const v = await invoke('query_dev_cache_sizes', { force });
		knihovny.velikosti = new Map(v.map((x) => [x.id, x]));
	} catch {
		/* velikost zůstane „nezjištěno" */
	}
	knihovny.nacitaVelikosti = false;
}

/// „Novější existuje" pro jednoho správce (jde na síť — jen na kliknutí).
export async function zkontrolovatSpravce(id) {
	if (knihovny.kontroluje.has(id)) return;
	knihovny.kontroluje = new Set([...knihovny.kontroluje, id]);
	try {
		const s = await invoke('check_dev_library_updates', { id });
		if (knihovny.dto) {
			knihovny.dto = {
				...knihovny.dto,
				managers: knihovny.dto.managers.map((m) => (m.id === id ? s : m))
			};
		}
	} catch (e) {
		if (knihovny.dto) {
			knihovny.dto = {
				...knihovny.dto,
				managers: knihovny.dto.managers.map((m) => (m.id === id ? { ...m, check_error: String(e) } : m))
			};
		}
	}
	const n = new Set(knihovny.kontroluje);
	n.delete(id);
	knihovny.kontroluje = n;
}

// ───────────────────────────── systémové ─────────────────────────────

class Systemove {
	dto = $state.raw(null);
	nacita = $state(false);
	chyba = $state('');
	vybrana = $state('cpp');
}
export const systemove = new Systemove();

export async function nacistSystemove(force = false) {
	if (systemove.nacita) return;
	if (systemove.dto && !force) return;
	systemove.nacita = true;
	try {
		systemove.dto = await invoke('query_dev_system_libs', { force });
		systemove.chyba = '';
	} catch (e) {
		if (!systemove.dto) systemove.chyba = String(e);
	}
	systemove.nacita = false;
}

// ───────────────────────────── formát ─────────────────────────────

export function pocet(n, jeden, dva, pet) {
	return `${n} ${n === 1 ? jeden : n >= 2 && n <= 4 ? dva : pet}`;
}

export function fmtVelikost(b) {
	if (b == null) return '—';
	if (b < 1024) return `${b} B`;
	const j = ['kB', 'MB', 'GB', 'TB'];
	let v = b / 1024;
	let i = 0;
	while (v >= 1024 && i < j.length - 1) {
		v /= 1024;
		i++;
	}
	return `${v.toLocaleString('cs-CZ', { maximumFractionDigits: v < 10 ? 1 : 0 })} ${j[i]}`;
}

/// „před 3 dny" — git historie se čte relativně, přesné datum je v title.
export function fmtPred(ts) {
	if (!ts) return '';
	const s = Math.max(0, Date.now() / 1000 - ts);
	if (s < 60) return 'teď';
	if (s < 3600) return `před ${Math.round(s / 60)} min`;
	if (s < 86400) {
		const h = Math.round(s / 3600);
		return h === 1 ? 'před hodinou' : `před ${h} h`;
	}
	const d = Math.round(s / 86400);
	if (d < 30) return d === 1 ? 'včera' : `před ${d} dny`;
	if (d < 365) return `před ${Math.round(d / 30)} měs.`;
	const r = Math.round(d / 365);
	return r === 1 ? 'před rokem' : `před ${r} lety`;
}

export function fmtDatum(ts) {
	if (!ts) return '';
	return new Date(ts * 1000).toLocaleString('cs-CZ', {
		day: 'numeric',
		month: 'numeric',
		year: 'numeric',
		hour: '2-digit',
		minute: '2-digit'
	});
}
