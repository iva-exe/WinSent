<script>
	import { posuvne } from '$lib/posuvne.js';
	// Programs (v4, SPEC kap. 5): inventář aplikací + mapa souborů.
	// Seznam vlevo, detail s mapou vpravo. Každá cesta nese zdroj +
	// confidence — guess je tečkovaně (nikdy netvrdit, co jen hádáme).
	import { onMount } from 'svelte';
	import { goto } from '$app/navigation';
	import { invoke } from '@tauri-apps/api/core';
	import { page } from '$app/state';
	import { openMenu, akceKopirovat, oddelovac } from '$lib/itemmenu.svelte.js';
	import {
		RefreshCw,
		Search,
		HardDrive,
		Database,
		Settings2,
		Archive,
		ScrollText,
		Blocks as AppsIcon,
		BookKey,
		Scale,
		ExternalLink,
		ShieldCheck,
		PackageX,
		Eraser,
		History
	} from 'lucide-svelte';
	import SystemBadge from '$lib/SystemBadge.svelte';
	import { roleProSoubor, systemPathInfo, titulek } from '$lib/mandatory.js';
	import { infoProgramu, odinstalace, patriWindows } from '$lib/programy.js';
	import AppIcon from '$lib/AppIcon.svelte';
	import NahledProcesu from '$lib/NahledProcesu.svelte';
	import { prefs, setPref } from '$lib/prefs.svelte.js';

	// Popisek štítku „součást Windows" v Programs — mluví o tom, co se
	// tady s položkou dá dělat.
	const NEODINSTALOVAVAT = 'Součást Windows — neodinstalovávat';


	let apps = $state([]);
	let procs = $state([]);
	// Předvyplněné hledání z jiné sekce (pravý klik → Najít zde).
	// Bez tohohle by odkaz jen přepnul stránku a uživatel by pak
	// hledal ručně to, na co zrovna klikal.
	let filter = $state(page.url.searchParams.get('q') ?? '');
	let segment = $state('all'); // all | desktop | msix | running
	let sortKey = $state('name'); // name | publisher | date | paths
	let selected = $state(null);
	let map = $state([]);
	// Výpočet velikostí běží vždy jen jeden (dir_size zatěžuje disk ve
	// službě). Dřív bool `sizing` zahodil požadavek na B, když se ještě
	// počítalo A — B pak zůstala s „—" a navíc ukazovala loader, který
	// patřil výpočtu A. Teď se pamatuje klíč běžícího výpočtu a poslední
	// požadavek, který přišel mezitím.
	let sizingKey = $state(null);
	let pendingSizesKey = null;
	// Klíč, jehož právě běžící výpočet zastaral (rescan během něj).
	let staleSizingKey = null;
	let sizing = $derived(sizingKey != null && sizingKey === selected?.identity_key);
	let loadError = $state('');

	// Ikony aplikací — stejný mechanismus jako Tasks (RGBA → canvas URL).
	let iconUrls = $state({});
	const iconState = new Map();

	function rgbaToUrl(icon) {
		const c = document.createElement('canvas');
		c.width = icon.w;
		c.height = icon.h;
		const ctx = c.getContext('2d');
		const img = new ImageData(new Uint8ClampedArray(icon.rgba), icon.w, icon.h);
		ctx.putImageData(img, 0, 0);
		return c.toDataURL();
	}

	async function fetchIcon(key) {
		const st = iconState.get(key) ?? 0;
		if (st >= 6 || st === 'done') return;
		iconState.set(key, st + 1);
		try {
			const icon = await invoke('query_icon', { identityKey: key });
			if (icon) {
				iconUrls[key] = rgbaToUrl(icon);
				iconState.set(key, 'done');
			}
		} catch {
			/* služba mimo — zkusí se příště */
		}
	}

	const roles = {
		install: { label: 'Instalace', icon: HardDrive },
		data: { label: 'Data', icon: Database },
		config: { label: 'Konfigurace', icon: Settings2 },
		cache: { label: 'Mezipaměť', icon: Archive },
		logs: { label: 'Logy', icon: ScrollText },
		registry: { label: 'Registry', icon: BookKey }
	};

	// Role cesty v mapě a co o ní ví sdílená klasifikace souborů (táž
	// jako ve Files). „Mezipaměť" smí stát jen u toho, co za ni považuje
	// klasifikace — tam jsou jen položky, u kterých to výrobce potvrzuje.
	// Inventář dává roli `cache` podle slova v názvu složky, a tak dřív
	// „Cache" svítilo i u Package Cache, bez které nejde program opravit
	// ani odinstalovat. Takovou cestu `roleProSoubor` vrátí jako data.
	function rolePolozky(p) {
		const { role, info } = roleProSoubor(p.path, p.role);
		return { r: roles[role] ?? roles.data, info };
	}

	const sources = {
		msi: 'MSI',
		msix: 'MSIX',
		registry: 'Registry',
		heuristic: 'Heuristika'
	};

	// Počet běžících procesů per identity_key (spojení s živým během).
	let running = $derived.by(() => {
		const m = new Map();
		for (const p of procs) {
			m.set(p.identity_key, (m.get(p.identity_key) ?? 0) + 1);
		}
		return m;
	});

	// Segment (Programy = klasické desktop instalace, Aplikace = MSIX
	// ze Store) + textový filtr + řazení.
	let shown = $derived.by(() => {
		const f = filter.trim().toLowerCase();
		let list = apps.filter((a) => {
			if (segment === 'desktop' && a.kind !== 'desktop') return false;
			if (segment === 'msix' && a.kind !== 'msix') return false;
			if (segment === 'running' && !running.get(a.identity_key)) return false;
			if (
				f &&
				!a.display_name.toLowerCase().includes(f) &&
				!(a.publisher ?? '').toLowerCase().includes(f)
			)
				return false;
			return true;
		});
		const cmp = {
			// Nejdřív sekce, teprve pak název.
			//
			// Samotné české řazení rozhází položky, které nezačínají
			// písmenem, po celé abecedě: „7-Zip" je před „A", ale
			// „µTorrent" až za „Z". Obě přitom patří do sekce „#", takže
			// ta by v seznamu vznikla dvakrát — jednou na začátku,
			// podruhé na konci.
			name: (a, b) => {
				const la = initial(a);
				const lb = initial(b);
				if (la !== lb) {
					// Sekce „#" nakonec, ať abeceda začíná písmenem.
					if (la === '#') return 1;
					if (lb === '#') return -1;
					return la.localeCompare(lb, 'cs');
				}
				return a.display_name.localeCompare(b.display_name, 'cs');
			},
			publisher: (a, b) => (a.publisher ?? '￿').localeCompare(b.publisher ?? '￿', 'cs'),
			date: (a, b) => (b.install_ts ?? 0) - (a.install_ts ?? 0),
			paths: (a, b) => b.path_count - a.path_count
		}[sortKey];
		return list.toSorted(cmp);
	});

	/// Písmeno sekce v abecedním pohledu; co nezačíná písmenem, jde do „#".
	function initial(a) {
		const c = a.display_name[0]?.toUpperCase() ?? '#';
		return /[A-ZÁ-Ž]/.test(c) ? c : '#';
	}

	// Seskupení seznamu do sekcí s hlavičkami — ať se v 500 položkách
	// dá orientovat: dle názvu → písmena, dle vydavatele → vydavatel,
	// dle instalace → měsíce.
	let groupedList = $derived.by(() => {
		const label = (a) => {
			if (sortKey === 'publisher') return a.publisher ?? 'Bez vydavatele';
			if (sortKey === 'date') {
				if (!a.install_ts) return 'Neznámé datum';
				const d = new Date(a.install_ts * 1000);
				return d.toLocaleDateString('cs-CZ', { month: 'long', year: 'numeric' });
			}
			if (sortKey === 'paths') return null;
			return initial(a);
		};
		const groups = [];
		let current = null;
		// Klíč sekce nese pořadí, ne jen popisek. Dva stejné popisky se
		// v seznamu objevit MOHOU (vydavatelé lišící se jen velikostí
		// písmen), a dvakrát stejný klíč znamená, že Svelte přestane
		// seznam správně překreslovat — klik na přepínač zobrazení pak
		// vypadá jako mrtvý, i když stav změnil.
		const open = (l) => {
			groups.push((current = { key: `${groups.length}:${l ?? ''}`, label: l, items: [] }));
		};
		for (const a of shown) {
			const l = label(a);
			if (l === null) {
				if (!current) open(null);
				current.items.push(a);
				continue;
			}
			if (!current || current.label !== l) open(l);
			current.items.push(a);
		}
		return groups;
	});

	// Co je program zač a smí se odinstalovat — jednou na načtení
	// inventáře, ne při každém překreslení seznamu o stovkách řádků.
	let klasifikace = $derived.by(() => {
		const m = new Map();
		for (const a of apps) m.set(a.identity_key, spocti(a));
		return m;
	});
	function spocti(a) {
		const info = infoProgramu(a);
		return {
			info,
			odin: odinstalace(a),
			// Runtime z Microsoftu (Visual C++, .NET) sdílená definice
			// počítá k Windows kvůli zámku, ale štítek „součást Windows"
			// by lhal — dostane místo něj „runtime".
			windows: patriWindows(a) && info?.druh !== 'runtime'
		};
	}
	const klas = (a) => klasifikace.get(a.identity_key) ?? spocti(a);

	/// Úlomek popisu („ovladač hardwaru — …") jako věta do detailu.
	const veta = (s) => (s ? s[0].toUpperCase() + s.slice(1) + '.' : '');

	let counts = $derived.by(() => ({
		desktop: apps.filter((a) => a.kind === 'desktop').length,
		msix: apps.filter((a) => a.kind === 'msix').length,
		running: apps.filter((a) => running.get(a.identity_key)).length
	}));

	function fmtSize(b) {
		if (b == null) return '—';
		if (b >= 1e9) return (b / 1e9).toFixed(1) + ' GB';
		if (b >= 1e6) return (b / 1e6).toFixed(1) + ' MB';
		if (b >= 1e3) return (b / 1e3).toFixed(0) + ' kB';
		return b + ' B';
	}

	function fmtDate(ts) {
		if (!ts) return '—';
		return new Date(ts * 1000).toLocaleDateString('cs-CZ');
	}

	// Pravý panel místo souborů ukazuje grafy zátěže programu. Přepíná
	// se vedle hledání, pravý klik → Náhled procesů přepínač zapne.
	const nahled = $derived(prefs.programyNahled);
	// identity_key → kdy naposledy běžel; jen posledních 24 hodin.
	let nedavno = $state.raw(new Map());

	async function load() {
		invoke('query_recent_apps', { from: Math.floor(Date.now() / 1000) - 86400 })
			.then((r) => (nedavno = new Map(r)))
			.catch(() => {});
		try {
			apps = await invoke('query_apps');
			loadError = '';
			// Bez ořezu: inventář je řazený podle jména, takže dřívější
			// slice(0, 400) nechal konec abecedy (VLC, VRChat…) natrvalo
			// s monogramem. Zátěž je ohraničená — hotové klíče jsou no-op
			// a bez ikony se po 6 pokusech přestane ptát.
			for (const a of apps) fetchIcon(a.identity_key);
		} catch (e) {
			loadError = String(e);
		}
		try {
			procs = await invoke('query_procs');
		} catch {
			procs = [];
		}
	}

	async function select(a) {
		selected = a;
		map = [];
		try {
			map = await invoke('query_app_map', { identityKey: a.identity_key });
		} catch {
			map = [];
		}
		// Velikosti rovnou a samy — cache z DB je hned, chybějící nebo
		// starší než den se dopočítají na pozadí (loader v řádcích).
		const dayAgo = Date.now() / 1000 - 86400;
		const stale = map.some(
			(p) => p.role !== 'registry' && (p.size_bytes == null || (p.size_ts ?? 0) < dayAgo)
		);
		if (stale) computeSizes(a.identity_key);
	}

	// `force` posílá jen rescan: běžící výpočet téže aplikace pak počítal
	// nad starým inventářem a musí proběhnout znovu. Bez toho se při
	// proklikávání A → B → A pouštěl dir_size pro A dvakrát po sobě
	// (u velké hry desítky sekund disku navíc), přestože čerstvý výsledek
	// A právě dobíhal.
	async function computeSizes(key, force = false) {
		if (sizingKey != null) {
			if (force && key === sizingKey) staleSizingKey = key;
			if (key === sizingKey && staleSizingKey !== key) {
				// Vybraná je zrovna počítaná aplikace — její výsledek se
				// použije, starší požadavek na jinou už neplatí.
				pendingSizesKey = null;
				return;
			}
			// Fronta s jedinou položkou: dopočítá se jen naposledy
			// vybraná aplikace, při proklikávání se výpočty nevrší.
			pendingSizesKey = key;
			return;
		}
		sizingKey = key;
		try {
			const fresh = await invoke('compute_app_sizes', { identityKey: key });
			// Uživatel mohl mezitím kliknout jinam — nepřepsat cizí mapu.
			if (selected?.identity_key === key) map = fresh;
		} catch {
			/* chyba se ukáže absencí velikostí */
		}
		sizingKey = null;
		if (staleSizingKey === key) staleSizingKey = null;
		const next = pendingSizesKey;
		pendingSizesKey = null;
		if (next && selected?.identity_key === next) computeSizes(next);
	}

	// Obnovení musí něco znamenat. Sken inventáře trvá přes 20 s —
	// dřív se jen poslal požadavek a UI mlčky četlo starou databázi,
	// takže se po odinstalaci nebo ručním smazání zdánlivě nic nedělo.
	// Teď se čeká na razítko dokončeného zápisu a načte se všechno:
	// seznam, cesty vybrané aplikace i jejich velikosti z disku.
	let rescanning = $state(false);

	// Počká, až sken zapíše nový inventář. Sken se rozjíždí do 2 s
	// a trvá ~20 s; 90 s je strop, po kterém se načte to, co v DB je.
	async function waitForScan(before) {
		for (let i = 0; i < 60; i++) {
			await new Promise((r) => setTimeout(r, 1500));
			const st = await invoke('query_inv_status');
			if (st.last_scan_ts > before && !st.scanning) return;
		}
	}

	async function rescan() {
		if (rescanning) return;
		rescanning = true;
		try {
			const before = (await invoke('query_inv_status')).last_scan_ts;
			await invoke('rescan_apps');
			await waitForScan(before);
			await load();
			// Cesty vybrané aplikace: mohly zmizet z disku (ruční úklid),
			// tak je přečteme znovu i s čerstvými velikostmi.
			if (selected) {
				const still = apps.find((a) => a.identity_key === selected.identity_key);
				if (still) {
					map = await invoke('query_app_map', { identityKey: selected.identity_key });
					computeSizes(selected.identity_key, true);
				} else {
					selected = null;
					map = [];
				}
			}
		} catch {
			/* služba mimo — seznam zůstane, jaký byl */
		}
		rescanning = false;
	}

	async function openPath(path) {
		try {
			await invoke('open_path', { path });
		} catch {
			/* registry větev / neexistující cesta */
		}
	}

	// ── Odinstalace (v8, SPEC 5.3): oficiální odinstalátor přes
	// validační vrstvu, po něm seznam zbytků k ruční revizi.
	let uninstPlan = $state(null); // { plan | deny, app }
	let uninstBusy = $state(false);
	let uninstToast = $state(null);
	let uninstRunning = $state(null); // { app, auditId, exeName, paths }
	let uninstResult = $state(null); // { app, stillInstalled, leftovers }

	// Kontextové menu programu.
	//
	// Hledá se jméno aplikace; vydavatel se přidá jen tehdy, když je
	// samotné jméno obecné („Launcher", „Update"). O tom rozhoduje
	// `openMenu` podle pořadí kandidátů.
	function menuProgram(e, a, run) {
		// Zámky odpovídají tomu, co odmítne služba: Store aplikace,
		// aktualizace, zákaz výrobce (NoRemove) a Windows. Dřív svítilo
		// „Odinstalovat" i u nich a končilo na „zamítnuto".
		const { odin } = klas(a);
		openMenu(e, {
			title: a.display_name,
			subtitle: a.publisher ?? '',
			hledat: [a.display_name, a.publisher],
			items: [
				{
					label: 'Odinstalovat',
					icon: 'trash',
					danger: true,
					disabled: !odin.smi,
					hint: odin.kratce,
					run: () => askUninstall(a)
				},
				{
					label: 'Náhled procesů',
					icon: 'graf',
					hint: run || nedavno.has(a.identity_key) ? '' : 'za 24 h neběžel',
					run: () => {
						setPref('programyNahled', true);
						select(a);
					}
				},
				run
					? {
							label: `Zobrazit ${run} běžících procesů`,
							icon: 'cpu',
							run: () => goto(`/tasks?q=${encodeURIComponent(a.display_name)}`)
						}
					: null,
				oddelovac,
				akceKopirovat(a.display_name),
				{
					label: 'Hledat verzi ke stažení',
					icon: 'web',
					hint: a.version ?? '',
					run: () =>
						invoke('search_web', {
							query: `${a.display_name} ${a.publisher ?? ''} download`.trim()
						})
				}
			]
		});
	}

	async function askUninstall(app) {
		uninstBusy = true;
		try {
			const r = await invoke('plan_uninstall', { identityKey: app.identity_key });
			uninstPlan = r.plan_id != null ? { plan: r, app } : { deny: r, app };
		} catch (e) {
			// Bez časovače toast („služba neběží…") visel napořád, i když
			// služba mezitím naběhla.
			uninstToast = { kind: 'deny', text: String(e) };
			setTimeout(() => (uninstToast = null), 6000);
		}
		uninstBusy = false;
	}

	// Odinstalátor spouští UI proces (běží pod tebou, ve tvé relaci) —
	// ne služba, která je jako SYSTEM v session 0 bez viditelné plochy.
	// Služba plán jen znovu zvaliduje, vydá příkaz a zapíše audit.
	async function confirmUninstall() {
		if (!uninstPlan?.plan || uninstBusy) return;
		const app = uninstPlan.app;
		const planId = uninstPlan.plan.plan_id;
		uninstBusy = true;
		uninstPlan = null;
		try {
			const r = await invoke('start_uninstall', { planId, identityKey: app.identity_key });
			if (r.deny_reason) {
				uninstToast = { kind: 'deny', text: r.deny_reason };
				setTimeout(() => (uninstToast = null), 6000);
			} else {
				uninstRunning = {
					app,
					auditId: r.audit_id,
					exeName: r.exe_name,
					paths: r.paths
				};
				watchUninstaller();
			}
		} catch (e) {
			uninstToast = { kind: 'deny', text: String(e) };
			setTimeout(() => (uninstToast = null), 6000);
		}
		uninstBusy = false;
	}


	// ── Úklid záznamu po programu, který na disku není ──
	// Odinstalovat se nedá, protože není co spustit — zbyl jen zápis
	// v registru. Úklid dělá služba: sahá jen na klíč a na složky, ve
	// kterých nic není, a prázdnost si ověřuje znovu těsně před
	// smazáním.
	let purgePlan = $state(null); // { plan | deny, app }
	let purgeBusy = $state(false);

	async function askPurge(app) {
		purgeBusy = true;
		try {
			const r = await invoke('plan_purge_ghost', { identityKey: app.identity_key });
			purgePlan = r.plan_id != null ? { plan: r, app } : { deny: r, app };
		} catch (e) {
			uninstToast = { kind: 'deny', text: String(e) };
			setTimeout(() => (uninstToast = null), 6000);
		}
		purgeBusy = false;
	}

	// Průběh úklidu: { app, phase } — phase 'work' | 'scan' | 'done' | 'fail'.
	// Okno drží, dokud není inventář přeskenovaný. Bez toho by uživatel
	// viděl smazanou položku dál v seznamu a myslel si, že se nic
	// nestalo — seznam totiž čte databázi, ne registr, a ta se sama
	// obnovuje až po hodinách.
	let purgeRun = $state(null);

	async function confirmPurge() {
		if (!purgePlan?.plan || purgeBusy) return;
		const app = purgePlan.app;
		const planId = purgePlan.plan.plan_id;
		purgeBusy = true;
		purgePlan = null;
		purgeRun = { app, phase: 'work', detail: '' };
		try {
			const r = await invoke('execute_plan', { planId });
			const ok = r.verdict === 'allow' && r.outcome === 'ok';
			if (!ok) {
				purgeRun = {
					app,
					phase: 'fail',
					detail: r.deny_reason ?? `nepodařilo se (${r.outcome ?? 'chyba'})`
				};
				purgeBusy = false;
				return;
			}
			// Zápis inventáře do databáze jde přes frontu, takže razítko
			// „sken hotový" může dorazit o kousek dřív než samotná data.
			// Čekáme proto na to, co nás zajímá — až položka ze seznamu
			// zmizí — a ne jen na razítko.
			purgeRun = { app, phase: 'scan', detail: '' };
			try {
				const before = (await invoke('query_inv_status')).last_scan_ts;
				await invoke('rescan_apps');
				await waitForScan(before);
			} catch {
				/* sken se nepovedlo vyžádat — seznam se srovná sám později */
			}
			await load();
			for (let i = 0; i < 10 && apps.some((a) => a.identity_key === app.identity_key); i++) {
				await new Promise((r) => setTimeout(r, 700));
				await load();
			}
			if (selected?.identity_key === app.identity_key) {
				selected = null;
				map = [];
			}
			purgeRun = { app, phase: 'done', detail: '' };
		} catch (e) {
			purgeRun = { app, phase: 'fail', detail: String(e) };
		}
		purgeBusy = false;
	}

	// Hlídá, jestli odinstalátor pořád běží. Odinstalátory se často samy
	// znovu spustí (kvůli právům správce nebo z kopie v temp), takže se
	// nespoléháme na jediný proces — a když se spleteme, uživatel má
	// v okně tlačítko „Hotovo", které to dokončí ručně.
	async function watchUninstaller() {
		const watched = uninstRunning;
		let gone = 0;
		// Odinstalátor se startuje s UAC — chvíli trvá, než se objeví.
		await new Promise((r) => setTimeout(r, 2500));
		while (uninstRunning === watched) {
			let running = true;
			try {
				running = await invoke('uninstall_running', { exeName: watched.exeName });
			} catch {
				running = false;
			}
			// Dvě měření po sobě, ať nás nespleteš mezi dvěma procesy.
			gone = running ? 0 : gone + 1;
			if (gone >= 2) {
				finishUninstall();
				return;
			}
			await new Promise((r) => setTimeout(r, 1500));
		}
	}

	// Odinstalátor skončil: projít cesty aplikace, ověřit registr,
	// obnovit inventář a ukázat, co zbylo.
	async function finishUninstall() {
		const run = uninstRunning;
		if (!run) return;
		uninstRunning = null;
		const beforeScan = await invoke('query_inv_status')
			.then((s) => s.last_scan_ts)
			.catch(() => 0);
		try {
			const r = await invoke('finish_uninstall', {
				auditId: run.auditId,
				identityKey: run.app.identity_key,
				paths: run.paths
			});
			uninstResult = {
				app: run.app,
				stillInstalled: r.still_installed,
				handedOff: r.handed_off,
				leftovers: r.leftovers
			};
			if (!r.still_installed) {
				// Registr už ověřila služba — aplikace je pryč. Ze seznamu
				// ji odebereme hned; celý sken inventáře trvá přes 20 s
				// a čekat na něj by vypadalo, že se nestalo nic.
				apps = apps.filter((a) => a.identity_key !== run.app.identity_key);
				if (selected?.identity_key === run.app.identity_key) selected = null;
			}
			// A po doběhnutí skenu ještě jednou pořádně — inventář si
			// srovná i to, co odinstalátor odnesl mimo naši mapu cest.
			// (`finish_uninstall` si o sken už řekl.)
			rescanning = true;
			waitForScan(beforeScan)
				.then(load)
				.finally(() => (rescanning = false));
		} catch (e) {
			uninstToast = { kind: 'deny', text: String(e) };
			setTimeout(() => (uninstToast = null), 6000);
		}
	}

	// „x procesů běží" → Tasks se zaskrolováním a probliknutím řádku.
	function gotoRunning(key) {
		goto('/tasks?hl=' + encodeURIComponent(key));
	}

	let totalSize = $derived.by(() => {
		let t = 0;
		let any = false;
		for (const p of map) {
			if (p.size_bytes != null && p.role !== 'registry') {
				t += p.size_bytes;
				any = true;
			}
		}
		return any ? t : null;
	});

	onMount(() => {
		load();
		const t = setInterval(load, 30000);
		return () => clearInterval(t);
	});
</script>

<div class="page">
	<header class="head">
		<h1>Programs</h1>
		<div class="seg" use:posuvne>
			<button class:active={segment === 'all'} onclick={() => (segment = 'all')}>
				Vše <i>{apps.length}</i>
			</button>
			<button class:active={segment === 'desktop'} onclick={() => (segment = 'desktop')}>
				Programy <i>{counts.desktop}</i>
			</button>
			<button class:active={segment === 'msix'} onclick={() => (segment = 'msix')}>
				Aplikace <i>{counts.msix}</i>
			</button>
			<button class:active={segment === 'running'} onclick={() => (segment = 'running')}>
				Běžící <i>{counts.running}</i>
			</button>
		</div>
		<select class="sort" bind:value={sortKey} title="Řazení">
			<option value="name">dle názvu</option>
			<option value="publisher">dle vydavatele</option>
			<option value="date">dle instalace</option>
			<option value="paths">dle počtu cest</option>
		</select>
		<button
			class="prepni"
			role="switch"
			aria-checked={nahled}
			aria-label="Náhled procesů místo souborů"
			title="Co ukazuje pravý panel"
			onclick={() => setPref('programyNahled', !nahled)}
		>
			<span class:zap={!nahled}>Soubory</span>
			<span class="sw" class:on={nahled}><span class="knob"></span></span>
			<span class:zap={nahled}>Náhled procesů</span>
		</button>
		<div class="filter">
			<Search size={14} />
			<input placeholder="hledat aplikaci…" bind:value={filter} />
		</div>
		<button
			class="refresh"
			class:spinning={rescanning}
			onclick={rescan}
			disabled={rescanning}
			title={rescanning ? 'Skenuji inventář…' : 'Přeskenovat inventář'}
		>
			<RefreshCw size={15} />
		</button>
	</header>

	{#if loadError}
		<p class="empty">Nelze načíst inventář: {loadError}</p>
	{:else}
		<div class="cols">
			<ul class="list" use:posuvne={{ vyber: '.row.active', druh: 'radek' }}>
				<!-- Prázdné zobrazení musí říct, že je prázdné. Bez toho
				     vypadá přepnutí na segment bez položek stejně jako
				     rozbité tlačítko. -->
				{#if !groupedList.length}
					<li class="empty-row label-tech">
						{#if !apps.length}
							načítám inventář…
						{:else if filter.trim()}
							hledání „{filter.trim()}" nic nenašlo
						{:else}
							v tomhle zobrazení není žádná aplikace
						{/if}
					</li>
				{/if}
				{#each groupedList as g (g.key)}
					{#if g.label}
						<li class="grp-head label-tech">{g.label}</li>
					{/if}
					{#each g.items as a (a.identity_key)}
						{@const run = running.get(a.identity_key) ?? 0}
						{@const k = klas(a)}
						<li>
							<button
								class="row"
								class:active={selected?.identity_key === a.identity_key}
								onclick={() => select(a)}
								oncontextmenu={(e) => menuProgram(e, a, run)}
							>
								<!-- KB aktualizace ikonu nemají nikde — šipky obnovy
								     řeknou víc než monogram „A". -->
								<AppIcon
									src={iconUrls[a.identity_key]}
									name={a.display_name}
									size={19}
									typ={a.is_update ? 'aktualizace' : ''}
								/>
								<span class="row-main">
									<span class="row-title">
										{a.display_name}
										{#if k.windows}<SystemBadge compact title={NEODINSTALOVAVAT} />{/if}
										{#if k.info}
											<span class="info-badge" data-druh={k.info.druh} title={veta(k.info.popis)}>
												{k.info.stitek}
											</span>
										{/if}
										{#if a.missing_install}
											<span
												class="ghost-badge"
												title="Instalační složka na disku neexistuje — po aplikaci zbyl jen záznam"
											>
												<PackageX size={14} /> chybí
											</span>
										{/if}
									</span>
									<span class="row-pub">{a.publisher ?? '—'}</span>
								</span>
								{#if run > 0 || nedavno.has(a.identity_key)}
									<span
										class="nedavno"
										title={run > 0
											? 'běží'
											: `naposledy běžel ${new Date(nedavno.get(a.identity_key) * 1000).toLocaleString('cs-CZ')}`}
									>
										<History size={13} />
									</span>
								{/if}
								{#if run > 0}
									<span class="run-dot" title="{run} běžících procesů">{run}</span>
								{/if}
								<span class="row-ver mono">{a.version ?? ''}</span>
							</button>
						</li>
					{/each}
				{/each}
			</ul>

			<section class="detail">
				{#if !selected}
					<!-- Prázdný stav uprostřed panelu, stejně jako v Network:
					     věta vlevo nahoře vypadala jako chyba načítání, ne jako
					     pokyn. -->
					<div class="d-none-sel">
						<AppsIcon size={30} />
						<p>Vyber aplikaci vlevo — uvidíš, kde všude na disku žije.</p>
					</div>
				{:else}
					{@const ks = klas(selected)}
					<div class="d-head">
						<AppIcon
							src={iconUrls[selected.identity_key]}
							name={selected.display_name}
							size={30}
							typ={selected.is_update ? 'aktualizace' : ''}
						/>
						<div class="d-title">
							<h2>
								{selected.display_name}
								{#if ks.windows}<SystemBadge title={NEODINSTALOVAVAT} />{/if}
								{#if ks.info}
									<span class="info-badge big" data-druh={ks.info.druh}>{ks.info.stitek}</span>
								{/if}
								{#if selected.missing_install && selected.uninstaller_missing}
									<span class="ghost-badge big">
										<PackageX size={16} /> instalace chybí na disku
									</span>
								{/if}
							</h2>
							<span class="d-meta">
								{selected.publisher ?? '—'} · {selected.version ?? '—'} ·
								instalace {fmtDate(selected.install_ts)}
								{#if running.get(selected.identity_key)}
									· <button
										class="run-link"
										onclick={() => gotoRunning(selected.identity_key)}
										title="Ukázat v Tasks"
									>
										{running.get(selected.identity_key)} procesů běží
										<ExternalLink size={12} />
									</button>
								{/if}
							</span>
						</div>
						<span class="size-btn" class:loading={sizing}>
							<Scale size={15} />
							{sizing ? 'počítám velikosti…' : totalSize != null ? fmtSize(totalSize) : '—'}
						</span>
						{#if selected.kind === 'desktop' && !patriWindows(selected)}
							{#if selected.missing_install && selected.uninstaller_missing}
								<!-- Program na disku není a chybí i odinstalátor,
								     zbyl po něm jen zápis v registru. Není co spustit,
								     takže se místo něj nabídne úklid záznamu. Když
								     odinstalátor žije (hra smazaná ze Steamu, steam.exe
								     je), služba úklid odmítne s „použij Odinstalovat" —
								     dřív se ale tlačítko Odinstalovat v tomhle stavu
								     neukázalo a detail vedl do slepé uličky. -->
								<button
									class="uninst-btn purge"
									disabled={purgeBusy}
									title="Odstraní zápis v registru a prázdné složky po programu"
									onclick={() => askPurge(selected)}
								>
									<Eraser size={15} /> Smazat z registru
								</button>
							{:else if ks.odin.smi}
								<button
									class="uninst-btn"
									disabled={uninstBusy}
									title="Spustí oficiální odinstalátor aplikace"
									onclick={() => askUninstall(selected)}
								>
									<PackageX size={15} /> Odinstalovat
								</button>
							{/if}
						{/if}
					</div>
					{#if nahled}
						<NahledProcesu klic={selected.identity_key} />
					{:else}
					<!-- Co je program zač a proč tu případně chybí
					     Odinstalovat. U Windows to říká už štítek
					     v nadpisu, tam se věta neopakuje. -->
					{#if ks.info || (!ks.odin.smi && !ks.windows)}
						<p class="d-info" data-druh={ks.info?.druh ?? ''}>
							{#if ks.info}{veta(ks.info.popis)}{/if}
							{#if !ks.odin.smi && !ks.windows}{ks.odin.duvod}{/if}
						</p>
					{/if}

					{#if map.length === 0}
						<p class="empty">Mapa souborů je prázdná (portable aplikace bez stop?).</p>
					{:else}
						<ul class="map">
							{#each map as p (p.path)}
								{@const { r, info } = rolePolozky(p)}
								<li class="map-row" class:guess={p.confidence === 'guess'}>
									<span class="m-role">
										<r.icon size={15} />
										{r.label}
										{#if info}
											<SystemBadge
												compact
												level={info.level}
												certainty={info.certainty}
												title={titulek(info)}
											/>
										{/if}
									</span>
									{#if p.role === 'registry'}
										<span class="m-path mono" title={p.path}>{p.path}</span>
									{:else}
										<button
											class="m-path mono m-link"
											title="Otevřít v Průzkumníku"
											onclick={() => openPath(p.path)}>{p.path}</button
										>
									{/if}
									<span class="m-src" data-conf={p.confidence}>
										{sources[p.source] ?? p.source}
									</span>
									<span class="m-size mono">
										{#if p.role === 'registry'}{''}
										{:else if p.size_bytes == null && sizing}<span class="m-load">···</span>
										{:else}{fmtSize(p.size_bytes)}{/if}
									</span>
								</li>
							{/each}
						</ul>
						<p class="legend">
							štítek = zdroj informace · <span class="lg-guess">tečkovaně</span> = odhad
							(heuristika) — MSI/MSIX je jistota, registry vysoká jistota
						</p>
					{/if}
					{/if}
				{/if}
			</section>
		</div>
	{/if}

	<!-- ── Odinstalace: plán → potvrzení (v8, T1) ── -->
	{#if uninstPlan}
		<div class="dlg-backdrop" role="presentation" onclick={() => (uninstPlan = null)} onkeydown={() => {}}>
			<div class="dlg" role="dialog" onclick={(e) => e.stopPropagation()} onkeydown={() => {}}>
				{#if uninstPlan.deny}
					<h2>Nelze odinstalovat</h2>
					<p class="d-why">{uninstPlan.deny.deny_reason}</p>
					<div class="d-actions">
						<button class="d-btn" onclick={() => (uninstPlan = null)}>Zavřít</button>
					</div>
				{:else}
					{@const infoOdin = klas(uninstPlan.app).info}
					<h2>Odinstalovat {uninstPlan.app.display_name}?</h2>
					<ul class="d-steps">
						{#each uninstPlan.plan.steps as s, i (i)}
							<li>{s.description}</li>
						{/each}
					</ul>
					<!-- Co se po odinstalaci stane mimo samotný program
					     (zařízení, jiné programy, ochrana). Až tady, těsně
					     před potvrzením — tam se to opravdu přečte. -->
					{#if infoOdin?.varovani}
						<p class="d-warn" class:silne={infoOdin.druh === 'zabezpeceni'}>
							{infoOdin.varovani}
						</p>
					{/if}
					<p class="d-note">
						Odinstalátor je od výrobce aplikace — jeho okno a dialogy jsou jeho, ne naše.
						Otevře se pod tvým účtem, stejně jako když ho spustíš z Ovládacích panelů; může
						se zeptat na oprávnění správce. Winsent po něm jen zkontroluje, co zbylo — bod
						obnovení nedělá, ten si Windows u instalací zakládají samy.
					</p>
					<div class="d-actions">
						<button class="d-btn" onclick={() => (uninstPlan = null)}>Zrušit</button>
						<button class="d-btn primary" disabled={uninstBusy} onclick={confirmUninstall}>
							{uninstBusy ? 'odinstalovávám…' : 'Spustit odinstalátor'}
						</button>
					</div>
				{/if}
			</div>
		</div>
	{/if}


	<!-- ── Úklid záznamu v registru: plán → potvrzení ── -->
	{#if purgePlan}
		<div class="dlg-backdrop" role="presentation" onclick={() => (purgePlan = null)} onkeydown={() => {}}>
			<div class="dlg" role="dialog" onclick={(e) => e.stopPropagation()} onkeydown={() => {}}>
				{#if purgePlan.deny}
					<h2>Nelze uklidit</h2>
					<p class="d-why">{purgePlan.deny.deny_reason}</p>
					<div class="d-actions">
						<button class="d-btn" onclick={() => (purgePlan = null)}>Zavřít</button>
					</div>
				{:else}
					<h2>Smazat záznam po {purgePlan.app.display_name}?</h2>
					<ul class="d-steps">
						{#each purgePlan.plan.steps as s, i (i)}
							<li>{s.description}</li>
						{/each}
					</ul>
					<p class="d-note">
						Program na disku není — zbyl po něm jen zápis v registru, kvůli kterému se
						pořád ukazuje v seznamu nainstalovaných. Smaže se ten zápis a složky, ve
						kterých nic není. Kdyby v nich cokoliv zbylo, služba to odmítne. Vrátit zpět
						to nejde, ale nepřijdeš o žádná data — žádná tam nejsou.
					</p>
					<div class="d-actions">
						<button class="d-btn" onclick={() => (purgePlan = null)}>Zrušit</button>
						<button class="d-btn primary" disabled={purgeBusy} onclick={confirmPurge}>
							{purgeBusy ? 'mažu…' : 'Smazat z registru'}
						</button>
					</div>
				{/if}
			</div>
		</div>
	{/if}


	<!-- ── Úklid běží: okno drží, dokud se seznam nesrovná ── -->
	{#if purgeRun}
		<div class="dlg-backdrop" role="presentation">
			<div class="dlg" role="dialog">
				{#if purgeRun.phase === 'fail'}
					<h2>Úklid se nepovedl</h2>
					<p class="d-why">{purgeRun.detail}</p>
					<div class="d-actions">
						<button class="d-btn" onclick={() => (purgeRun = null)}>Zavřít</button>
					</div>
				{:else if purgeRun.phase === 'done'}
					<h2>Hotovo</h2>
					<p class="d-note">
						Po programu <b>{purgeRun.app.display_name}</b> už v registru nic není a seznam
						je srovnaný s realitou.
					</p>
					<div class="d-actions">
						<button class="d-btn primary" onclick={() => (purgeRun = null)}>Zavřít</button>
					</div>
				{:else}
					<h2>Uklízím záznam po {purgeRun.app.display_name}</h2>
					<ul class="d-steps">
						<li class:d-active={purgeRun.phase === 'work'}>
							{#if purgeRun.phase === 'work'}
								<RefreshCw size={14} class="ico-spin" />
							{:else}✓{/if}
							mažu zápis v registru a prázdné složky
						</li>
						<li class:d-active={purgeRun.phase === 'scan'}>
							{#if purgeRun.phase === 'scan'}
								<RefreshCw size={14} class="ico-spin" />
							{:else}·{/if}
							přeskenovávám seznam programů
						</li>
					</ul>
					<p class="d-note">
						Zavřít to nejde — seznam programů čte databázi, ne registr, takže dokud se
						nepřeskenuje, ukazoval by smazanou položku dál. Chvilku to trvá.
					</p>
				{/if}
			</div>
		</div>
	{/if}

	<!-- ── Běžící odinstalátor: okno má uživatel, my jen čekáme ── -->
	{#if uninstRunning}
		<div class="dlg-backdrop" role="presentation">
			<div class="dlg" role="dialog">
				<h2>Odinstalovávám {uninstRunning.app.display_name}</h2>
				<p class="d-note">
					Odinstalátor běží ve vlastním okně — dokonči ho tam. Když se okno neukázalo, hledej
					ho na hlavním panelu; může čekat na potvrzení oprávnění správce.
				</p>
				<p class="d-why">
					Až skončí, projdeme všechny cesty aplikace a ukážeme, co po ní zbylo. Poznáme to
					sami — a když ne, klikni na Hotovo.
				</p>
				<div class="d-actions">
					<button class="d-btn" onclick={finishUninstall}>Hotovo, zkontroluj</button>
				</div>
			</div>
		</div>
	{/if}

	<!-- ── Výsledek: co zbylo na disku. Ukázat, nemazat. ── -->
	{#if uninstResult}
		<div
			class="dlg-backdrop"
			role="presentation"
			onclick={() => (uninstResult = null)}
			onkeydown={() => {}}
		>
			<div class="dlg" role="dialog" onclick={(e) => e.stopPropagation()} onkeydown={() => {}}>
				{#if uninstResult.handedOff}
					<!-- Steam a spol. se z odinstalace vrací okamžitě a
					     práci udělají až po potvrzení ve svém okně. Hlásit
					     tady „selhalo" znamenalo posílat člověka pořád
					     dokola dělat něco, co se nikdy nepokazilo. -->
					<h2>Odinstalaci převzal launcher</h2>
					<p class="d-note">
						{uninstResult.app.display_name} spravuje jiný program (Steam, Epic Games a podobně).
						Winsent mu odinstalaci předal — dokonči ji v jeho okně. Až bude hotovo, zmizí
						aplikace ze seznamu sama při dalším skenu.
					</p>
				{:else if uninstResult.stillInstalled}
					<h2>{uninstResult.app.display_name} je pořád nainstalovaná</h2>
					<p class="d-note">
						V registru je dál — odinstalátor nejspíš skončil dřív, než odinstalaci dokončil
						(zavřený nebo zrušený). Můžeš to zkusit znovu.
					</p>
				{:else}
					<h2>{uninstResult.app.display_name} odinstalováno</h2>
				{/if}
				{#if uninstResult.leftovers.length}
					<p class="d-note">
						Na disku zůstalo {uninstResult.leftovers.length} položek. Často jsou to tvoje data —
						profily, nastavení, uložené pozice ve hře. Projdi si je a smaž jen to, co opravdu
						nechceš.
					</p>
					<ul class="d-steps">
						{#each uninstResult.leftovers as p (p)}
							{@const info = systemPathInfo(p)}
							<!-- Zbytky se mažou ručně, a tak u nich musí být
							     totéž, co ví Files: že jde o mezipaměť, data
							     nebo věc, na kterou se nesahá. -->
							<li>
								<button
									class="left-path mono"
									onclick={() => openPath(p)}
									title="Otevřít v Průzkumníku">{p}</button
								>
								{#if info}
									<SystemBadge
										compact
										level={info.level}
										certainty={info.certainty}
										title={titulek(info)}
									/>
								{/if}
							</li>
						{/each}
					</ul>
				{:else if !uninstResult.stillInstalled}
					<p class="d-note">Na disku po ní nic nezbylo — všechny známé cesty jsou pryč.</p>
				{/if}
				<div class="d-actions">
					<button class="d-btn" onclick={() => (uninstResult = null)}>Zavřít</button>
				</div>
			</div>
		</div>
	{/if}
	{#if uninstToast}
		<div class="dlg-toast {uninstToast.kind}">{uninstToast.text}</div>
	{/if}
</div>

<style>
	.page {
		display: flex;
		flex-direction: column;
		gap: 14px;
		height: 100%;
		min-height: 0;
	}
	.head {
		display: flex;
		align-items: center;
		gap: 12px;
	}
	.head h1 {
		font-size: 1.15rem;
		font-weight: 600;
		letter-spacing: 0.02em;
	}
	.sub {
		color: var(--text-faint);
		font-size: var(--fs-sm);
	}
	.filter {
		display: flex;
		align-items: center;
		gap: 6px;
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		padding: 4px 8px;
		color: var(--text-dim);
		background: var(--surface);
	}
	.filter input {
		background: none;
		border: none;
		outline: none;
		color: var(--text);
		font: inherit;
		font-size: var(--fs-md);
		width: 170px;
	}
	.refresh {
		background: none;
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		color: var(--text-dim);
		padding: 5px 7px;
		cursor: pointer;
		display: grid;
		place-items: center;
	}
	.refresh:hover {
		color: var(--text);
		border-color: var(--border-strong);
	}
	/* Sken běží desítky sekund — otáčení je jediné, co uživateli řekne,
	   že se něco děje a že má smysl počkat. */
	.refresh:disabled {
		cursor: default;
	}
	/* Točí se JEN ikona. Třída se schválně nejmenuje „spin" — tak se
	   jmenuje globální pravidlo ve Files a to by roztočilo celý rámeček
	   tlačítka. */
	.refresh.spinning :global(svg) {
		animation: refresh-spin 1.1s linear infinite;
	}
	@keyframes refresh-spin {
		to {
			transform: rotate(360deg);
		}
	}

	.seg {
		display: flex;
		gap: 2px;
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		padding: 2px;
		background: var(--surface);
	}
	.seg button {
		background: none;
		border: none;
		color: var(--text-dim);
		font: inherit;
		font-size: var(--fs-sm);
		padding: 4px 10px;
		border-radius: 3px;
		cursor: pointer;
		display: flex;
		align-items: center;
		gap: 6px;
	}
	.seg button i {
		font-style: normal;
		font-family: var(--font-mono);
		font-size: var(--fs-2xs);
		color: var(--text-faint);
	}
	.seg button.active {
		background: var(--surface-hover);
		color: var(--text);
		box-shadow: inset 0 0 0 1px var(--border-strong);
	}
	/* Select ve stejném jazyce jako segmenty — tmavý, bez nativního vzhledu. */
	.sort {
		appearance: none;
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		color: var(--text-dim);
		font: inherit;
		font-size: var(--fs-md);
		padding: 6px 26px 6px 10px;
		cursor: pointer;
		color-scheme: dark;
		background-image: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='10' height='6'%3E%3Cpath d='M1 1l4 4 4-4' stroke='%239a9aa1' fill='none' stroke-width='1.5'/%3E%3C/svg%3E");
		background-repeat: no-repeat;
		background-position: right 9px center;
	}
	.sort:hover {
		color: var(--text);
		border-color: var(--border-strong);
	}
	/* Rozbalený seznam — WebView2 jinak kreslí bílé pozadí. */
	.sort option {
		background-color: #16171c;
		color: var(--text);
	}
	/* Aplikace, po které zbyl jen záznam — instalační složka je pryč. */
	/* Odinstalace + dialogy (stejný jazyk jako Files/Tasks) */
	/* Úklid registru není odinstalace — jantarová říká „pozor, ale
	   nepřijdeš o data", ne „nebezpečí". */
	.uninst-btn.purge {
		color: var(--warn);
		border-color: color-mix(in srgb, var(--warn) 45%, transparent);
	}
	.uninst-btn.purge:hover {
		background: color-mix(in srgb, var(--warn) 12%, transparent);
	}
	.uninst-btn {
		display: flex;
		align-items: center;
		gap: 6px;
		background: var(--panel);
		border: 1px solid color-mix(in srgb, var(--warn) 40%, var(--border));
		border-radius: var(--radius-sm);
		color: var(--warn);
		font: inherit;
		font-size: var(--fs-sm);
		padding: 6px 12px;
		cursor: pointer;
		white-space: nowrap;
	}
	.uninst-btn:hover {
		border-color: var(--warn);
	}
	.uninst-btn:disabled {
		opacity: 0.6;
		cursor: wait;
	}
	.dlg-backdrop {
		position: fixed;
		inset: 0;
		background: rgba(8, 9, 11, 0.62);
		display: grid;
		place-items: center;
		z-index: 40;
	}
	.dlg {
		width: min(620px, 92vw);
		background: #16171c;
		border: 1px solid var(--border-strong);
		border-radius: var(--radius-lg);
		padding: 20px 22px;
	}
	.dlg h2 {
		font-size: 1.05rem;
		margin-bottom: 10px;
	}
	/* Krok, který zrovna běží — zbytek zůstává tlumený. */
	.d-steps li.d-active {
		color: var(--text);
	}
	.d-steps li {
		display: flex;
		align-items: center;
		gap: 8px;
	}
	:global(.d-steps .ico-spin) {
		animation: purge-spin 1.1s linear infinite;
		flex: none;
	}
	@keyframes purge-spin {
		to {
			transform: rotate(360deg);
		}
	}
	.d-steps {
		list-style: none;
		margin: 0 0 12px;
		padding: 0;
		max-height: 42vh;
		overflow-y: auto;
		font-size: var(--fs-lg);
	}
	.d-steps li {
		padding: 5px 0;
		border-bottom: 1px dashed var(--border);
		word-break: break-all;
	}
	.left-path {
		background: none;
		border: none;
		color: var(--text);
		font: inherit;
		font-size: var(--fs-md);
		text-align: left;
		cursor: pointer;
		padding: 0;
		word-break: break-all;
	}
	.left-path:hover {
		color: var(--accent);
		text-decoration: underline;
	}
	.d-why {
		color: var(--danger);
		font-size: var(--fs-xl);
		margin-bottom: 12px;
	}
	.d-note {
		font-size: var(--fs-md);
		color: var(--text-faint);
		margin-bottom: 14px;
		line-height: 1.5;
	}
	.d-actions {
		display: flex;
		justify-content: flex-end;
		gap: 8px;
	}
	.d-btn {
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		color: var(--text);
		font: inherit;
		font-size: var(--fs-lg);
		padding: 7px 14px;
		cursor: pointer;
	}
	.d-btn.primary {
		border-color: color-mix(in srgb, var(--warn) 50%, transparent);
		color: var(--warn);
	}
	.dlg-toast {
		position: fixed;
		bottom: 18px;
		left: 50%;
		transform: translateX(-50%);
		padding: 9px 16px;
		border-radius: var(--radius);
		background: #16171c;
		border: 1px solid var(--border-strong);
		font-size: var(--fs-lg);
		z-index: 50;
	}
	.dlg-toast.ok {
		color: var(--ok);
	}
	.dlg-toast.deny {
		color: var(--danger);
	}

	.ghost-badge {
		display: inline-flex;
		align-items: center;
		gap: 4px;
		font-size: var(--fs-2xs);
		color: var(--warn);
		border: 1px dotted color-mix(in srgb, var(--warn) 55%, transparent);
		border-radius: 999px;
		padding: 1px 7px;
		margin-left: 5px;
		vertical-align: -1px;
		flex: none;
	}
	.ghost-badge.big {
		font-size: var(--fs-xs);
		padding: 2px 9px;
	}
	/* Co program je (runtime, ovladač, aktualizace…). Informace, ne
	   poplach — tlumeně, jen bezpečnostní software jantarově: jeho
	   odinstalace má následky pro celý počítač. */
	.info-badge {
		display: inline-flex;
		align-items: center;
		font-size: var(--fs-2xs);
		color: var(--text-dim);
		border: 1px solid var(--border-strong);
		border-radius: 999px;
		padding: 0 7px;
		margin-left: 5px;
		vertical-align: 1px;
		white-space: nowrap;
	}
	.info-badge.big {
		font-size: var(--fs-xs);
		font-weight: 400;
		padding: 2px 9px;
		margin-left: 8px;
		vertical-align: 2px;
	}
	.info-badge[data-druh='zabezpeceni'] {
		color: var(--warn);
		border-color: color-mix(in srgb, var(--warn) 45%, transparent);
	}
	/* Věta pod nadpisem detailu: co to je a proč chybí Odinstalovat. */
	.d-info {
		margin: -4px 0 14px;
		font-size: var(--fs-md);
		color: var(--text-dim);
		line-height: 1.5;
	}
	.d-info[data-druh='zabezpeceni'] {
		color: var(--warn);
	}
	/* Následky odinstalace v potvrzovacím dialogu. */
	.d-warn {
		font-size: var(--fs-md);
		color: var(--warn);
		margin-bottom: 12px;
		line-height: 1.5;
	}
	.d-warn.silne {
		color: var(--danger);
		font-size: var(--fs-lg);
	}

	.mand {
		display: inline-flex;
		align-items: center;
		gap: 4px;
		color: var(--net-down);
		vertical-align: -2px;
		margin-left: 4px;
	}
	.mand.big {
		font-size: var(--fs-xs);
		text-transform: uppercase;
		letter-spacing: 0.06em;
		border: 1px solid color-mix(in srgb, var(--net-down) 40%, transparent);
		border-radius: 999px;
		padding: 2px 8px;
		margin-left: 8px;
	}
	.grp-head {
		position: sticky;
		top: 0;
		background: rgba(22, 23, 28, 0.92);
		padding: 5px 12px 4px;
		font-size: var(--fs-2xs);
		color: var(--text-faint);
		border-bottom: 1px dashed var(--border);
		z-index: 1;
	}
	.empty-row {
		padding: 18px 12px;
		color: var(--text-faint);
		font-size: var(--fs-xs);
	}
	.m-load {
		color: var(--text-faint);
		animation: pulse 1s ease infinite;
	}
	@keyframes pulse {
		50% {
			opacity: 0.35;
		}
	}
	.size-btn.loading {
		color: var(--text-dim);
		animation: pulse 1.2s ease infinite;
	}

	.cols {
		display: grid;
		grid-template-columns: minmax(380px, 500px) 1fr;
		gap: 14px;
		min-height: 0;
		flex: 1;
	}
	.list {
		list-style: none;
		margin: 0;
		padding: 0;
		overflow-y: auto;
		border: 1px dashed var(--border);
		border-radius: var(--radius);
		background: var(--surface);
	}
	.row {
		width: 100%;
		display: flex;
		align-items: center;
		gap: 10px;
		padding: 7px 12px;
		background: none;
		border: none;
		border-bottom: 1px dashed var(--border);
		color: var(--text);
		cursor: pointer;
		text-align: left;
		font: inherit;
	}
	.row:hover {
		background: var(--surface-hover);
	}
	.row.active {
		background: var(--surface-hover);
		box-shadow: inset 2px 0 0 var(--accent);
	}
	.app-icon {
		width: 18px;
		height: 18px;
		flex: none;
		border-radius: 3px;
	}
	.app-icon.big {
		width: 30px;
		height: 30px;
	}
	.app-icon.ph {
		background: var(--surface-hover);
		border: 1px dashed var(--border);
		display: inline-block;
	}
	.row-main {
		display: flex;
		flex-direction: column;
		min-width: 0;
		flex: 1;
	}
	.row-title {
		font-size: var(--fs-lg);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.row-pub {
		font-size: var(--fs-xs);
		color: var(--text-faint);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.row-ver {
		font-size: var(--fs-2xs);
		color: var(--text-faint);
		max-width: 76px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	/* Nevýrazné schválně: je to poznámka, ne stav. */
	.nedavno {
		display: inline-grid;
		flex: none;
		color: var(--text-faint);
	}
	.prepni {
		margin-left: auto;
		display: inline-flex;
		align-items: center;
		gap: 8px;
		padding: 4px 2px;
		border: 0;
		background: none;
		color: var(--text-faint);
		font: inherit;
		font-size: var(--fs-sm);
		white-space: nowrap;
		cursor: pointer;
	}
	.prepni:hover {
		color: var(--text-dim);
	}
	.prepni .zap {
		color: var(--text);
	}
	.prepni span {
		transition: color 180ms ease;
	}
	/* Bílý, ne zelený: obě strany jsou rovnocenné, nic se nezapíná. */
	.prepni .sw {
		position: relative;
		flex: none;
		width: 38px;
		height: 21px;
		border-radius: 999px;
		border: 1px solid var(--border-strong);
		background: var(--surface-hover);
	}
	.prepni .knob {
		position: absolute;
		top: 2px;
		left: 2px;
		width: 15px;
		height: 15px;
		border-radius: 50%;
		background: var(--text);
		transition: transform 200ms cubic-bezier(0.3, 0.8, 0.25, 1);
	}
	.prepni .sw.on .knob {
		transform: translateX(17px);
	}
	.run-dot {
		font-family: var(--font-mono);
		font-size: var(--fs-2xs);
		color: var(--ok);
		border: 1px solid color-mix(in srgb, var(--ok) 45%, transparent);
		border-radius: 999px;
		padding: 0 6px;
		text-shadow: var(--glow-ok);
	}

	.detail {
		border: 1px dashed var(--border);
		border-radius: var(--radius);
		background: var(--surface);
		padding: 16px;
		overflow-y: auto;
		min-height: 0;
	}
	.d-head {
		display: flex;
		align-items: center;
		gap: 12px;
		margin-bottom: 14px;
	}
	.d-title {
		min-width: 0;
		flex: 1;
	}
	.d-head h2 {
		font-size: 1.15rem;
		font-weight: 600;
	}
	.d-meta {
		font-size: var(--fs-md);
		color: var(--text-dim);
	}
	.run-link {
		background: none;
		border: none;
		padding: 0;
		font: inherit;
		font-size: var(--fs-md);
		color: var(--ok);
		cursor: pointer;
		display: inline-flex;
		align-items: center;
		gap: 4px;
		text-shadow: var(--glow-ok);
	}
	.run-link:hover {
		text-decoration: underline;
	}
	.size-btn {
		display: flex;
		align-items: center;
		gap: 6px;
		background: var(--panel);
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		color: var(--text);
		font: inherit;
		font-size: var(--fs-sm);
		padding: 6px 10px;
		cursor: pointer;
		white-space: nowrap;
	}
	.size-btn:hover {
		border-color: var(--border-strong);
	}
	.size-btn:disabled {
		opacity: 0.6;
		cursor: wait;
	}

	.map {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	.map-row {
		display: grid;
		grid-template-columns: 134px 1fr auto 96px;
		gap: 12px;
		align-items: center;
		padding: 9px 12px;
		background: var(--panel);
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		font-size: var(--fs-xl);
	}
	.map-row.guess .m-path {
		text-decoration: underline dotted var(--text-faint);
		text-underline-offset: 3px;
	}
	.m-role {
		display: flex;
		align-items: center;
		gap: 7px;
		color: var(--text-dim);
		font-size: var(--fs-md);
	}
	.m-path {
		font-size: var(--fs-md);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		direction: rtl;
		text-align: left;
	}
	.m-link {
		background: none;
		border: none;
		padding: 0;
		color: var(--text);
		cursor: pointer;
		min-width: 0;
	}
	.m-link:hover {
		color: var(--accent);
		text-decoration: underline;
		text-underline-offset: 3px;
	}
	.m-src {
		font-size: var(--fs-2xs);
		text-transform: uppercase;
		letter-spacing: 0.06em;
		padding: 2px 7px;
		border-radius: 999px;
		border: 1px solid var(--border-strong);
		color: var(--text-dim);
	}
	.m-src[data-conf='exact'] {
		color: var(--ok);
		border-color: color-mix(in srgb, var(--ok) 40%, transparent);
	}
	.m-src[data-conf='guess'] {
		border-style: dotted;
		color: var(--text-faint);
	}
	.m-size {
		font-size: var(--fs-md);
		text-align: right;
		color: var(--text-dim);
	}
	.legend {
		margin-top: 10px;
		font-size: var(--fs-xs);
		color: var(--text-faint);
	}
	.lg-guess {
		text-decoration: underline dotted;
		text-underline-offset: 3px;
	}
	.mono {
		font-family: var(--font-mono);
	}
	/* Prázdný stav pravého panelu — ikona a věta uprostřed, stejně jako
	   v Network. Text v rohu panelu vypadal jako chybová hláška. */
	.d-none-sel {
		height: 100%;
		display: flex;
		flex-direction: column;
		align-items: center;
		justify-content: center;
		gap: 10px;
		color: var(--text-faint);
		font-size: var(--fs-lg);
		text-align: center;
	}
	.d-none-sel p {
		margin: 0;
		max-width: 34ch;
		line-height: 1.5;
	}
	.empty {
		color: var(--text-faint);
		font-size: var(--fs-lg);
		padding: 18px;
	}
</style>
