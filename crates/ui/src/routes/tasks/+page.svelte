<script>
	import { invoke } from '@tauri-apps/api/core';
	import { zatezSystemu } from '$lib/sysload.js';
	import { colorForLoad, colorForTemp, barvaTermoText, barvaBunky, jeNula, cislo, fmtMem, fmtBps } from '$lib/barvy.js';
	import { prefs } from '$lib/prefs.svelte.js';
	import { itemMenu, openMenu, akceKopirovat, oddelovac } from '$lib/itemmenu.svelte.js';
	import { dialog } from '$lib/dialog.js';
	import { pocet } from '$lib/widgets/pomoc.js';
	import { onMount } from 'svelte';
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { flushSync, tick, untrack } from 'svelte';
	import { rozbalRadky } from '$lib/rozbal.js';
	import { daemon } from '$lib/daemon.svelte.js';
	import LiveChart from '$lib/LiveChart.svelte';
	import SadaGrafu from '$lib/SadaGrafu.svelte';
	import SekceOsy from '$lib/SekceOsy.svelte';
	import { Osa } from '$lib/osa.svelte.js';
	import { posuvne } from '$lib/posuvne.js';
	import Sparkline from '$lib/Sparkline.svelte';
	import Num from '$lib/Num.svelte';
	import SystemBadge from '$lib/SystemBadge.svelte';
	import AppIcon from '$lib/AppIcon.svelte';
	import { isSystemApp } from '$lib/mandatory.js';
	import { ukonceniProcesu, nejprisnejsi, VAROVANI_SLUZBA } from '$lib/procesy.js';
	import {
		Cpu,
		MemoryStick,
		Zap,
		ArrowDown,
		ArrowUp,
		HardDrive,
		Lock,
		Search,
		ChevronRight
	} from 'lucide-svelte';

	// Buffery na celou dostupnou historii (1 h retence surových vzorků).
	const CAP = 90000; // 24 h: 1s vzorky (1 h) + 10s/1m agregáty kaskády
	// Vyhlazení kolísavých hodnot v tabulce (klouzavý průměr).
	//
	// Tabulka se dřív přeskupovala jen jednou za tři sekundy, aby
	// netancovala — jenže hodnoty se mezitím překreslovaly každou
	// sekundu, takže seznam běžně ukazoval 4,7 % pod 3,2 %. Pořadí
	// prostě odporovalo číslům, podle kterých se řadilo.
	//
	// Řadit každý vzorek to opravuje, ale samo o sobě je to nepoužitelné:
	// změřeno (brána sortchurn na 227 procesech) se pak přehází 5 z 10
	// pozic každou sekundu. Ne proto, že by hodnoty divoce skákaly —
	// průměrný skok je 0,18 p.b. — ale protože jsou aplikace namačkané
	// těsně u sebe a i takový skok je prohodí.
	//
	// Vyhlazená hodnota řeší obojí najednou: řadí se KAŽDÝ vzorek podle
	// TÉHOŽ čísla, které je ve sloupci vidět, a přeháže se jen 1,8
	// pozice za sekundu. α=0,3 je kompromis — skoková změna je z 90 %
	// promítnutá za 7 s, z poloviny za 2 s.
	const SMOOTH = 0.3;

	let ts = $state([]);
	let cpu = $state([]);
	let mem = $state([]);
	let sys = $state([]);
	let gpu = $state([]);
	let down = $state([]);
	let up = $state([]);

	let system = $state(null);
	let procs = [];
	let error = $state('');
	let historyLoaded = false;
	let historieBezi = false;
	let historieZnovu = 0;

	// Metrika grafu — procentní režimy mají gradient, Síť/Disk dvě série.
	let mode = $state('sys');
	const modes = [
		{ id: 'prehled', label: 'Přehled' },
		{ id: 'sys', label: 'Systém' },
		{ id: 'cpu', label: 'CPU' },
		{ id: 'ram', label: 'RAM' },
		{ id: 'gpu', label: 'GPU' },
		{ id: 'disk', label: 'Disk' },
		{ id: 'net', label: 'Síť' },
		{ id: 'temp', label: 'Teploty' }
	];
	const chartValues = $derived(
		mode === 'cpu' ? cpu : mode === 'ram' ? mem : mode === 'gpu' ? gpu : mode === 'net' ? down : sys
	);
	const chartValues2 = $derived(mode === 'net' ? up : null);

	// Osa je společná pro všechny záložky — přepnutí z Přehledu na CPU
	// zůstane na místě, které si člověk našel.
	const osa = new Osa();
	// Teplota se hýbe pomalu: její záložka začíná na celém dni.
	const osaTeplot = new Osa(86400);

	// ── Sekce pod osou: která aplikace nejvíc zatěžovala systém nebo
	// tu jeho část, kterou záložka ukazuje ──
	// Historii skládá služba po 10 s, konec osy doplňují živé vzorky
	// z tabulky (síť v ní není, u té stačí služba). Čísla druhů jsou
	// v protokolu, `hodnota` je z aplikace v tabulce.
	const DRUHY = {
		sys: { druh: 0, co: 'systém', hodnota: (g) => g.sys_pct },
		cpu: { druh: 1, co: 'procesor', hodnota: (g) => g.cpu_pct },
		ram: {
			druh: 2,
			co: 'paměť',
			hodnota: (g) => (g.ws_bytes / ((system?.mem_total_mb || Infinity) * 1048576)) * 100
		},
		gpu: { druh: 3, co: 'grafiku', hodnota: (g) => g.gpu_pct ?? 0 },
		disk: { druh: 4, co: 'disk', bajty: true, hodnota: (g) => g.disk_bps },
		net: { druh: 5, co: 'síť', bajty: true }
	};
	const druhSekci = $derived(mode === 'prehled' || mode === 'temp' ? 'sys' : mode);
	const coSekci = $derived(DRUHY[druhSekci]);
	// Druh → body.
	let topHist = $state.raw({});
	let topZive = $state.raw({});
	const top = $derived.by(() => {
		const hist = topHist[druhSekci] ?? [];
		const posledni = hist.at(-1)?.ts ?? 0;
		return [...hist, ...(topZive[druhSekci] ?? []).filter((b) => b.ts > posledni)];
	});
	$effect(() => {
		druhSekci;
		untrack(nactiTop);
	});

	async function nactiTop() {
		if (document.hidden) return;
		const d = druhSekci;
		const ted = Math.floor(Date.now() / 1000);
		const od = (topHist[d]?.at(-1)?.ts ?? ted - 86400) + 1;
		try {
			const r = await invoke('query_top_history', { druh: DRUHY[d].druh, from: od, to: ted });
			// Dva dotazy naráz (přepnutí a časovač) by přidaly totéž dvakrát.
			const stare = topHist[d] ?? [];
			if ((stare.at(-1)?.ts ?? 0) >= od) return;
			const nove = r.body.map(([ts, i, sys]) => ({
				ts,
				sys,
				key: r.aplikace[i][0],
				name: r.aplikace[i][1]
			}));
			if (nove.length)
				topHist = { ...topHist, [d]: [...stare.filter((b) => b.ts > ted - 90000), ...nove] };
			for (const [k] of r.aplikace) if (k && !iconUrls[k]) fetchIcon(k);
		} catch {
			/* služba mimo — osa zůstane bez sekcí */
		}
	}

	function pridejTop() {
		const { hodnota, bajty } = coSekci;
		if (!hodnota || !displayGroups.length) return;
		const g = displayGroups.reduce((x, y) => (hodnota(x) >= hodnota(y) ? x : y));
		const sys = hodnota(g);
		// Stejný práh jako ve službě: mezi samými nulami nevede nikdo.
		const nekdo = sys >= (bajty ? 1024 : 0.1);
		topZive = {
			...topZive,
			[druhSekci]: [
				...(topZive[druhSekci] ?? []).slice(-180),
				{
					ts: Math.floor(Date.now() / 1000),
					key: nekdo ? g.key : '',
					name: g.app_name,
					sys: nekdo ? sys : 0
				}
			]
		};
	}

	// ── Teploty: čidlo → { ts, v, min, max } ──
	// Historii po 10 s dává služba, konec řady procesoru a grafiky
	// doplňují živé vzorky. Čidlo, které nehlásí, v seznamu vůbec není.
	let teploty = $state({});
	const teplotyVidet = $derived(mode === 'temp' || mode === 'prehled');
	let teplotyDo = 0;
	let teplotyBezi = false;
	$effect(() => {
		if (teplotyVidet) untrack(nactiTeploty);
	});

	async function nactiTeploty() {
		if (document.hidden || !teplotyVidet || teplotyBezi) return;
		teplotyBezi = true;
		try {
			const ted = Math.floor(Date.now() / 1000);
			// Konec se čte znovu: poslední kbelík nebyl celý a teploty disků
			// se zapisují o chvíli později.
			const od = Math.max(teplotyDo - 60, ted - 86400);
			const r = await invoke('query_teploty', { from: od, to: ted });
			const nove = { cpu: r.cpu, gpu: r.gpu };
			for (const [i, body] of r.disky) nove[`disk${i}`] = body;
			const out = {};
			for (const k of new Set([...Object.keys(teploty), ...Object.keys(nove)])) {
				const ts = [];
				const v = [];
				const pridej = (t, c) => {
					ts.push(t);
					v.push(c);
				};
				const body = nove[k] ?? [];
				const konec = body.at(-1)?.[0] ?? null;
				const s = teploty[k];
				const zacatek = body[0]?.[0] ?? Infinity;
				// Co je před dotaženým úsekem, úsek sám a živé vzorky za ním.
				s?.ts.forEach((t, i) => t >= ted - 86400 && t < zacatek && pridej(t, s.v[i]));
				for (const [t, c] of body) pridej(t, c);
				if (konec != null) s?.ts.forEach((t, i) => t >= konec + 10 && pridej(t, s.v[i]));
				if (!ts.length) continue;
				out[k] = { ts, v, min: Math.min(...v), max: Math.max(...v) };
				if (konec != null) teplotyDo = Math.max(teplotyDo, konec);
			}
			teploty = out;
		} catch {
			/* služba mimo — křivky zůstanou, jak byly */
		}
		teplotyBezi = false;
	}

	function pridejTeplotu(k, t, c) {
		if (c == null || !teploty[k]) return;
		push(teploty[k].ts, t);
		push(teploty[k].v, c);
	}

	const grafyTeplot = $derived(
		Object.keys(teploty)
			.sort((a, b) => poradiCidla(a) - poradiCidla(b))
			.map((k) => ({
				id: `temp-${k}`,
				cidlo: k,
				nazev: `Teplota ${jmenoCidla(k, 'disku')}`,
				mode: 'temp',
				...doTeraz(k)
			}))
	);
	/// Disk se měří po půl minutě; do dalšího měření platí poslední
	/// hodnota, jinak by křivka končila kus před okrajem.
	function doTeraz(k) {
		const { ts: t, v } = teploty[k];
		const ted = ts.at(-1);
		const od = ted - t.at(-1);
		if (!k.startsWith('disk') || !(od > 0 && od <= 90)) return { ts: t, values: v };
		return { ts: [...t, ted], values: [...v, v.at(-1)] };
	}
	const poradiCidla = (k) => (k === 'cpu' ? -2 : k === 'gpu' ? -1 : Number(k.slice(4)));
	function jmenoCidla(k, disk = 'disk') {
		if (k === 'cpu') return 'CPU';
		if (k === 'gpu') return 'GPU';
		const i = Number(k.slice(4));
		const model = statics?.disks?.find((d) => d.index === i)?.model;
		return `${disk} ${i}${model ? ` · ${model}` : ''}`;
	}
	/// Teplota čidla teď, nebo v zamčeném čase (null = tehdy se neměřila).
	function teplotaCidla(k) {
		const { ts, v } = teploty[k];
		const t = pinned ?? Date.now() / 1000;
		let i = ts.length - 1;
		if (pinned != null) while (i > 0 && Math.abs(ts[i - 1] - t) <= Math.abs(ts[i] - t)) i--;
		return Math.abs(ts[i] - t) <= 90 ? v[i] : null;
	}

	// Přehled: všechny grafy pod sebou.
	const grafyPrehledu = $derived([
		{ id: 'sys', nazev: 'Systém', mode: 'sys', ts, values: sys },
		{ id: 'cpu', nazev: 'CPU', mode: 'cpu', ts, values: cpu },
		{ id: 'ram', nazev: 'RAM', mode: 'ram', ts, values: mem },
		{ id: 'gpu', nazev: 'GPU', mode: 'gpu', ts, values: gpu },
		...(statics?.disks ?? []).map((d) => {
			const s = diskSeries[d.index] ?? { ts: [], r: [], w: [] };
			return {
				id: `disk${d.index}`,
				nazev: `Disk ${d.index} · ${d.model}`,
				mode: 'net',
				ts: s.ts,
				values: s.r,
				values2: s.w,
				popisky: ['čtení', 'zápis']
			};
		}),
		{ id: 'net', nazev: 'Síť', mode: 'net', ts, values: down, values2: up },
		...grafyTeplot
	]);

	const grafyDisku = $derived(grafyPrehledu.filter((g) => g.id.startsWith('disk')));

	// Statické info komponent (názvy, RAM moduly…) — jednou ze služby.
	let statics = $state(null);
	// Opakování při nedostupné službě se musí s odchodem ze stránky
	// zastavit. Dřív časovač nikdo nerušil: každá návštěva Tasks při
	// spadlé službě přidala další nekonečnou smyčku dotazů, která běžela
	// i v ostatních sekcích. Příznak je potřeba vedle clearTimeout —
	// invoke může zrovna běžet a jeho catch by jinak naplánoval nový
	// časovač až po úklidu.
	let staticsTimer = null;
	let zniceno = false;
	async function loadStatics() {
		if (zniceno) return;
		try {
			statics = await invoke('query_sys_info');
		} catch {
			if (!zniceno) staticsTimer = setTimeout(loadStatics, 3000);
		}
	}

	// Per-disk série pro záložku Disk: index → {ts, r, w}.
	let diskSeries = $state({});
	// Součet disků (pro readout a dlaždici System).
	let diskTot = $state([]);

	// Zátěž systému: průměr komponent tažený k maximu podle výše maxima
	// (CPU 100 + RAM 20 ⇒ 100; CPU 20 + RAM 60 ⇒ ~52). GPU se počítá,
	// jen když je dostupné.
	// Proč je prázdno. Prázdná tabulka je nejhorší možná odpověď: služba
	// hlásí, že běží (na ping odpovídá jiné vlákno než sampler), a přitom
	// není co ukázat. Tohle se zeptá napřímo a řekne, co tomu stroji nejde.
	let health = $state(null);
	async function checkHealth() {
		try {
			health = await invoke('query_collector_health');
		} catch {
			health = null;
		}
	}

	// Věta pod prázdnou tabulkou.
	let emptyWhy = $derived.by(() => {
		// Řádky jsou, jen je schoval filtr.
		if (displayRows.length) return `filtru „${filter.trim()}“ nic neodpovídá`;
		if (!daemon.alive) return 'služba neběží';
		if (!health) return 'načítám procesy…';
		// Sampler ještě nestihl první vzorek — po startu služby je to
		// otázka vteřiny, takže hlásit poruchu by bylo předčasné.
		if (health.last_sample_ts === 0 && health.uptime_s < 10) return 'načítám procesy…';
		if (health.last_sample_ts === 0) {
			const co = health.degraded?.length
				? health.degraded.map(([k]) => k).join(', ')
				: 'příčina neznámá';
			return `procesy se nedaří načíst (${co}) — zkus restartovat počítač`;
		}
		return 'načítám procesy…';
	});

	// Hover a zámek času (klik do grafu). Zámek má přednost.
	let hover = $state(null);
	let pinned = $state(null);
	const focusTs = $derived(pinned ?? hover?.t ?? null);
	const focusIdx = $derived(focusTs == null ? null : nearestIdx(focusTs));

	function nearestIdx(t) {
		if (!ts.length) return null;
		let lo = 0;
		let hi = ts.length - 1;
		while (lo < hi) {
			const mid = (lo + hi) >> 1;
			if (ts[mid] < t) lo = mid + 1;
			else hi = mid;
		}
		if (lo > 0 && Math.abs(ts[lo - 1] - t) < Math.abs(ts[lo] - t)) lo -= 1;
		return lo;
	}

	// Stav tasků a detailů z minulosti — VÝHRADNĚ pro zámek (klik do
	// grafu). Hover ukazuje jen hodnoty v hlavičce, list nechává živý.
	let histProcs = $state(null);
	let histDetail = $state(null);
	// Okno historie jader kolem zámku (±30 s) pro mini grafy s linkou.
	let pinnedCores = $state(null); // { byCore: number[][], marker: number }
	let histTimer = null;
	// Generace zámku. Řetězec dotazů po návratu porovná svou generaci
	// s aktuální a zastaralý výsledek zahodí. Dřív se nekontrolovalo
	// nic: odemčení mezi spuštěním časovače a návratem query_procs_at
	// našlo histProcs ještě null, nic nevyčistilo, a řetězec pak tabulku
	// natrvalo přepnul do minulosti (pollProcs ji při histProcs
	// neobnovuje a klik mimo graf bez zámku nic nedělá). Stejně tak
	// pomalejší řetězec starého zámku přepsal tabulku nového. Porovnává
	// se generace, ne hodnota `pinned` — klik na tentýž bod dá stejnou
	// hodnotu a starý a nový řetězec by se nerozlišily.
	// Obyčejná proměnná, ne $state: nemá spouštět reaktivitu.
	let histGen = 0;

	// Závislost POUZE na `pinned` (untrack) — jinak by efekt reagoval
	// i na každý tick dat a stahoval historii pořád dokola.
	$effect(() => {
		const t = pinned;
		untrack(() => {
			clearTimeout(histTimer);
			const gen = ++histGen;
			if (t == null) {
				if (histProcs || histDetail || pinnedCores) {
					histProcs = null;
					histDetail = null;
					pinnedCores = null;
					refreshTable();
				}
				return;
			}
			histTimer = setTimeout(async () => {
				const ts0 = Math.round(t);
				// Všechny tři dotazy naráz a výsledky až po kontrole
				// generace — tím zmizí i mezistav, kdy byl histProcs už
				// nový a histDetail ještě starý.
				const [procs, detail, pts] = await Promise.all([
					invoke('query_procs_at', { ts: ts0 }).catch(() => null),
					invoke('query_detail_at', { ts: ts0 }).catch(() => null),
					invoke('query_core_history', { from: ts0 - 30, to: ts0 + 30 }).catch(() => null)
				]);
				if (gen !== histGen) return;
				// Okno jader ±30 s — zamčený bod vyjde doprostřed mini grafů.
				let cores = null;
				try {
					if (pts) {
						const tsSet = [...new Set(pts.map((p) => p[0]))].sort((a, b) => a - b);
						const tsIdx = new Map(tsSet.map((v, i) => [v, i]));
						const byCore = [];
						for (const [pt, core, pct] of pts) {
							(byCore[core] ??= new Array(tsSet.length).fill(null))[tsIdx.get(pt)] = pct;
						}
						const target = detail?.ts ?? ts0;
						let marker = tsSet.findIndex((v) => v >= target);
						if (marker === -1) marker = tsSet.length - 1;
						cores = { byCore, marker };
					}
				} catch {
					cores = null;
				}
				histProcs = procs;
				histDetail = detail;
				pinnedCores = cores;
				refreshTable();
				// Ikony i pro identity_key z náhledu historie.
				refreshIcons();
			}, 150);
		});
	});

	// Zdroje detail sekce: při zámku data z historie, jinak živá.
	//
	// Při zámku se na živá data NEPADÁ, ani když historie pro ten čas
	// není (ještě se nenačetla, nebo je starší než retence detailu):
	// jádra a disky z teď vedle grafu zamčeného do minulosti vypadala
	// jako tehdejší stav a nikde nebylo poznat, že nejsou.
	const dCores = $derived(pinned != null ? (histDetail?.cores ?? []) : (system?.cores ?? []));
	const dDisks = $derived(pinned != null ? (histDetail?.disks ?? []) : (system?.disks ?? []));
	const dGpu = $derived(
		pinned != null
			? histDetail?.gpu && {
					...histDetail.gpu,
					vram_total_mb: system?.gpu?.vram_total_mb ?? null
				}
			: system?.gpu
	);
	// VRAM jako podíl z celku — dlaždice se barví stejně jako „použito"
	// u RAM. Celek historie nenese, bere se ze živého adaptéru (viz dGpu);
	// null = celek neznámý, pak zůstane výchozí barva.
	const dVramPct = $derived.by(() => {
		const celkem = dGpu?.vram_total_mb ?? system?.gpu?.vram_total_mb;
		return dGpu?.vram_used_mb != null && celkem ? (dGpu.vram_used_mb / celkem) * 100 : null;
	});
	// Hodnoty dlaždic System/RAM/Síť při zámku z hlavních bufferů.
	const dIdx = $derived(pinned != null ? focusIdx : null);
	const dCpuPct = $derived(dIdx != null ? cpu[dIdx] : system?.cpu_pct);
	const dMemPct = $derived(dIdx != null ? mem[dIdx] : mem.at(-1));
	const dGpuPct = $derived(dIdx != null ? gpu[dIdx] : system?.gpu_pct);
	// Dlaždice enginů GPU (stejné grafy má Správce úloh). Kreslí se jen
	// ty, které ŽIVÝ adaptér hlásí — při zámku času se rozložení
	// nepřeskládá, hodnoty jen přejdou na „—" (do historie nejdou).
	const GPU_ENGINY = [
		['eng_3d', '3d'],
		['eng_copy', 'kopírování'],
		['eng_video_dec', 'video dekódování'],
		['eng_video_enc', 'video kódování'],
		['eng_compute', 'výpočty']
	];
	const dGpuEnginy = $derived(GPU_ENGINY.filter(([k]) => system?.gpu?.[k] != null));
	// Teplota CPU jen z PawnIO; při zámku z historie (null = tehdy nebyla).
	const dCpuTemp = $derived(pinned != null ? (histDetail?.cpu_temp_c ?? null) : system?.cpu_temp_c);
	// Dlaždice teploty CPU se kreslí, jakmile ŽIVÝ vzorek teplotu z PawnIO
	// jednou přinesl — ne podle každého vzorku. Na AMD se čtení vynechá,
	// když sběrnici PCI zrovna drží jiný nástroj (LibreHardwareMonitor,
	// FanControl), a řada dlaždic by pak poskakovala. Zámek času rozložení
	// taky nemění, hodnota jen přejde na „—", když tehdy teplota nebyla.
	let cpuTeplotaMeri = $state(false);
	const dDown = $derived(dIdx != null ? down[dIdx] : system?.net_rx_bps);
	const dUp = $derived(dIdx != null ? up[dIdx] : system?.net_tx_bps);
	const dDiskTot = $derived(dIdx != null ? diskTot[dIdx] : diskTot.at(-1));

	// Název komponenty do hlavičky detailu (SPEC 15.4 — vše o komponentě
	// pohromadě u ní).
	const ramSummary = $derived.by(() => {
		const mods = statics?.ram_modules ?? [];
		if (!mods.length) return '';
		// Modul s velikostí 0 = deska ji nehlásí; do součtu nepatří a
		// souhrn pak nesmí tvrdit přesné číslo.
		const znamé = mods.filter((m) => m.size_mb > 0);
		const totalGb = znamé.reduce((a, m) => a + m.size_mb, 0) / 1024;
		const vel = !znamé.length
			? '? GB'
			: znamé.length < mods.length
				? `nejméně ${cislo(totalGb)} GB`
				: `${cislo(totalGb)} GB`;
		const speed = mods[0]?.configured_mts || mods[0]?.speed_mts || '?';
		const typ = mods[0]?.mem_type ? ` ${mods[0].mem_type}` : '';
		return `${vel}${typ} (${mods.length}×) @ ${speed} MT/s`;
	});
	const detailName = $derived(
		mode === 'cpu'
			? (statics?.cpu_name ?? '')
			: mode === 'gpu'
				? (statics?.gpu_name ?? '')
				: mode === 'ram'
					? ramSummary
					: mode === 'disk'
						? `${statics?.disks?.length ?? 0} fyzických`
						: ''
	);

	// ── Detail sekce: historie jader (sparklines) + síťové špičky ──
	let coresHist = $state([]);
	let peakDown = $state(0);
	let peakUp = $state(0);

	// ── Tabulka: seřazené procesy (pořadí = vyhlazené hodnoty) ──
	let displayRows = $state([]);
	let sortKey = $state('sys_pct');
	let sortDir = $state(-1);
	// Filtr (v1 DoD: řazení + filtr) — jméno nebo PID.
	// Předvyplněné hledání z jiné sekce (pravý klik → Zobrazit procesy).
	let filter = $state(page.url.searchParams.get('q') ?? '');
	// Pohled: seskupené aplikace (default, v2) / plochý seznam procesů.
	let viewMode = $state('apps');
	// Byl předchozí obsah tabulky ze živých dat? (viz vyhlazování)
	let prevLive = false;

	const visibleRows = $derived.by(() => {
		const q = filter.trim().toLowerCase();
		if (!q) return displayRows;
		// Hledá se i podle jména aplikace — v seskupeném pohledu je to
		// jediné jméno, které je vidět.
		return displayRows.filter(
			(r) =>
				r.name.toLowerCase().includes(q) ||
				r.app_name.toLowerCase().includes(q) ||
				String(r.pid).includes(q)
		);
	});

	function buildRows() {
		const total = (system?.mem_total_mb ?? 0) * 1024 * 1024;
		const live = !histProcs;
		const src = histProcs ? histProcs.rows : procs;
		// Předchozí (už vyhlazené) hodnoty podle PID. V historii se
		// nevyhlazuje — tam musí být přesně ten vzorek, na který
		// uživatel ukazuje v grafu.
		//
		// Podmínka `prevLive` řeší návrat ze zamčeného času: v tabulce
		// tehdy sedí řádky staré klidně minuty a smíchat je s čerstvým
		// vzorkem by dalo čísla, která nikdy nenastala. První živý
		// vzorek po odemčení se proto bere celý.
		const prev = live && prevLive ? new Map(displayRows.map((r) => [r.pid, r])) : null;
		prevLive = live;
		return src.map((p) => {
			const was = prev?.get(p.pid);
			const ease = (cur, key) => (was?.[key] != null ? was[key] + (cur - was[key]) * SMOOTH : cur);
			// Vyhlazují se jen kolísavé veličiny. Paměť a vlákna se mezi
			// vzorky skoro nehýbou a mají sedět přesně (paměť se porovnává
			// se Správcem úloh).
			const cpu_pct = ease(p.cpu_pct, 'cpu_pct');
			// null = neznámo (vzorek historie z doby před GPU sloupcem),
			// ne nula — tabulka to musí rozlišit.
			const gpu_pct = p.gpu_pct == null ? null : ease(p.gpu_pct, 'gpu_pct');
			const disk_bps = ease((p.disk_r_bps ?? 0) + (p.disk_w_bps ?? 0), 'disk_bps');
			return {
			pid: p.pid,
			// Rodič je potřeba pro „Ukončit skupinu": strom se dá ukončit
			// jen od jednoho procesu a ten se hledá jako kořen skupiny.
			// Historie ho nemusí mít → null.
			parent_pid: p.parent_pid ?? null,
			// Bez času vzniku se proces nedá ukončit: validační vrstva
			// jím ověřuje, že je to pořád tentýž proces a ne cizí, který
			// mezitím dostal recyklované PID. Dokud tu chyběl, pravý klik
			// se tiše ztratil — askKill() se bez něj rovnou vrací.
			create_time: p.create_time ?? null,
			name: p.name,
			cpu_pct,
			ws_bytes: p.ws_bytes,
			threads: p.threads ?? null,
			disk_bps,
			gpu_pct,
			// VRAM v MB, bez vyhlazení jako paměť. Jen živě — historie ji
			// nemá, takže tam null (stejně jako bez čítače).
			vram_mb: p.vram_mb ?? null,
			sys_pct: zatezSystemu([cpu_pct, total > 0 ? (p.ws_bytes / total) * 100 : null]),
			// Identita aplikace (v2). Historie ji nemá → fallback na jméno.
			identity_key: p.identity_key ?? `name:${p.name}`,
			// Surová identita (null u historie bez identit) — pro ikony.
			// Náhradní `name:` klíč výš slouží jen seskupení; jako `klic`
			// pro AppIcon by vypadal jako chráněný systémový proces a dal
			// by systémovou ikonu i lsass.exe ze Stažených.
			identita: p.identity_key ?? null,
			app_name: p.app_name ?? p.name,
			// '' místo null → řazení podle vydavatele funguje stringově.
			publisher: p.publisher ?? '',
			protection: p.protection ?? 'user',
			confidence: p.confidence ?? 'exact',
			// Smí se nabídnout ukončení? Počítá se jednou za vzorek, ne
			// při každém vykreslení — z verdiktu žije menu i štítek
			// „součást Windows" u řádku. Identita jde dovnitř SUROVÁ
			// (null u historie bez identit), ne náhradní `name:` klíč
			// z řádku výš: ten by jinak vypadal jako proces bez souboru.
			ukonceni: ukonceniProcesu({
				protection: p.protection ?? 'user',
				identity_key: p.identity_key ?? null,
				name: p.name
			})
			};
		});
	}

	// Rozbalené skupiny (strom aplikace → procesy).
	let expanded = $state(new Set());
	// Skupina, která se právě sbaluje: řádky ještě stojí, šipka už ne.
	let zavirana = $state(null);
	let dokonci = () => {};
	// Během animace se tabulka nepřeřazuje: řádky by odjely pod hranou,
	// která je zrovna odkrývá. Nový vzorek těch 200 ms počká.
	let hybeSe = false;
	let cekaVzorek = false;
	// Přibylé řádky by prohlížeč „dorovnal“ posunem stránky, aby to pod
	// nimi zůstalo stát, a animace by začala skokem.
	function predAnimaci(tr) {
		hybeSe = true;
		tr.closest('table').style.overflowAnchor = 'none';
	}
	function poAnimaci(tr) {
		hybeSe = false;
		const t = tr.closest('table');
		if (t) {
			void t.offsetHeight;
			t.style.overflowAnchor = '';
		}
		if (cekaVzorek) refreshTable();
	}
	function detiSkupiny(tr) {
		const out = [];
		for (let r = tr.nextElementSibling; r?.classList.contains('child'); r = r.nextElementSibling) out.push(r);
		return out;
	}
	async function toggleGroup(key, tr) {
		// Klik uprostřed animace: předchozí se dokončí hned.
		dokonci();
		predAnimaci(tr);
		if (!expanded.has(key)) {
			expanded = new Set([...expanded, key]);
			await tick();
			dokonci = rozbalRadky(tr, detiSkupiny(tr), 1, () => poAnimaci(tr));
			return;
		}
		zavirana = key;
		dokonci = rozbalRadky(tr, detiSkupiny(tr), -1, () => {
			flushSync(() => {
				const s = new Set(expanded);
				s.delete(key);
				expanded = s;
				zavirana = null;
			});
			poAnimaci(tr);
		});
	}

	// Součty za aplikaci z jejích procesů. Stejná funkce slouží pro
	// zobrazení (čerstvé hodnoty každou sekundu) i pro určení pořadí
	// při reorderu — jinak by se řadilo podle jiných čísel, než jaká
	// jsou v tabulce vidět.
	function aggregate(rows) {
		const map = new Map();
		for (const p of rows) {
			let g = map.get(p.identity_key);
			if (!g) {
				g = {
					key: p.identity_key,
					identita: p.identita,
					app_name: p.app_name,
					publisher: p.publisher,
					// Nejpřísnější třída ve skupině (pro ikonu zámku).
					protection: p.protection,
					confidence: p.confidence,
					children: [],
					cpu_pct: 0,
					ws_bytes: 0,
					disk_bps: 0,
					gpu_pct: null,
					vram_mb: null,
					threads: 0,
					sys_pct: 0
				};
				map.set(p.identity_key, g);
			}
			g.children.push(p);
			g.cpu_pct += p.cpu_pct;
			g.ws_bytes += p.ws_bytes;
			g.disk_bps += p.disk_bps;
			if (p.gpu_pct != null) g.gpu_pct = (g.gpu_pct ?? 0) + p.gpu_pct;
			if (p.vram_mb != null) g.vram_mb = (g.vram_mb ?? 0) + p.vram_mb;
			g.threads += p.threads ?? 0;
			if (protRank(p.protection) < protRank(g.protection)) g.protection = p.protection;
			if (p.confidence === 'guess') g.confidence = 'guess';
		}
		// Sys zátěž skupiny ze součtu CPU + podílu RAM.
		const total = (system?.mem_total_mb ?? 0) * 1024 * 1024;
		for (const g of map.values()) {
			g.sys_pct = zatezSystemu([g.cpu_pct, total > 0 ? (g.ws_bytes / total) * 100 : null]);
			// Ukončení skupiny se řídí jejím nejpřísnějším procesem.
			g.ukonceni = nejprisnejsi(g.children.map((c) => c.ukonceni));
		}
		return [...map.values()];
	}

	// Hotové skupiny se zmrazeným pořadím — plní je refreshTable ze
	// VŠECH řádků, ne z odfiltrovaných.
	let displayGroups = $state([]);

	// Filtr vybírá celé aplikace, nesahá do jejich součtů. Kdyby se
	// skupiny skládaly až z odfiltrovaných procesů, ukazoval by řádek
	// aplikace součet jen přes tu část, která zrovna prošla filtrem —
	// tedy číslo, které nikde jinde neplatí.
	const groups = $derived.by(() => {
		const q = filter.trim().toLowerCase();
		if (!q) return displayGroups;
		return displayGroups.filter(
			(g) =>
				g.app_name.toLowerCase().includes(q) ||
				(g.publisher ?? '').toLowerCase().includes(q) ||
				g.children.some((p) => p.name.toLowerCase().includes(q) || String(p.pid).includes(q))
		);
	});

	// Pořadí přísnosti pro výběr ikony skupiny.
	function protRank(p) {
		return { critical: 0, protected: 1, system: 2, user: 3 }[p] ?? 3;
	}

	function sortRows(rows) {
		return rows.sort((a, b) => {
			const va = a[sortKey];
			const vb = b[sortKey];
			const cmp = typeof va === 'string' ? va.localeCompare(vb, 'cs') : (va ?? -1) - (vb ?? -1);
			// Stabilní dorovnání PIDem — stejné hodnoty se nepřehazují.
			return cmp !== 0 ? cmp * sortDir : a.pid - b.pid;
		});
	}

	// Sloupec přeložený na úroveň aplikace: aplikace nemá vlastní PID
	// a jmenuje se jinak než její proces (Discord vs Discord.exe).
	function groupSortKey() {
		return sortKey === 'name' || sortKey === 'pid' ? 'app_name' : sortKey;
	}

	// Aplikace se řadí podle SVÝCH součtů.
	//
	// Dřív se řadily jen procesy a pořadí aplikace určoval ten její
	// proces, který se v seřazeném seznamu trefil první. Sloupec tedy
	// ukazoval součet za aplikaci, ale řadil podle jednoho jejího
	// procesu — u aplikací s víc procesy to dávalo pořadí, které
	// s ničím v tabulce nesouhlasilo.
	function sortGroups(gs) {
		const k = groupSortKey();
		return gs.sort((a, b) => {
			const va = a[k];
			const vb = b[k];
			const cmp = typeof va === 'string' ? va.localeCompare(vb, 'cs') : (va ?? -1) - (vb ?? -1);
			return cmp !== 0 ? cmp * sortDir : a.app_name.localeCompare(b.app_name, 'cs');
		});
	}

	// Dorazil nový vzorek: přepočítat hodnoty (posune vyhlazení o krok)
	// a seřadit. Řadí se pokaždé — o klid seznamu se stará vyhlazení
	// hodnot, ne zmrazené pořadí (viz SMOOTH).
	function refreshTable() {
		cekaVzorek = hybeSe;
		if (hybeSe) return;
		// Přeřazený řádek prohlížeč přesune a fokus klávesnice tím ztratí.
		const f = document.activeElement;
		displayRows = sortRows(buildRows());
		regroup();
		if (f?.closest('tbody')) tick().then(() => f !== document.activeElement && f.isConnected && f.focus({ preventScroll: true }));
	}

	// Jen přeřadit to, co už je na obrazovce (klik na hlavičku sloupce,
	// přepnutí pohledu). Odděleně od příjmu vzorku schválně: společná
	// cesta by na každý klik posunula vyhlazení o krok navíc, aniž by
	// přišla nová data.
	function resort() {
		dokonci();
		displayRows = sortRows([...displayRows]);
		regroup();
	}

	// Aplikace se staví ze VŠECH řádků — filtr se uplatní až při
	// vykreslení, ať součty zůstanou celé.
	function regroup() {
		displayGroups = sortGroups(aggregate(displayRows));
	}

	function setSort(key) {
		if (sortKey === key) {
			sortDir = -sortDir;
		} else {
			sortKey = key;
			sortDir = key === 'name' || key === 'publisher' ? 1 : -1;
		}
		resort();
	}

	/// Přidá vzorek do řady a ořízne ji na strop.
	///
	/// Zapisuje se NA MÍSTĚ. Dřív to bylo `[...arr.slice(-(CAP-1)), v]`,
	/// tedy dvě celé kopie pole na každou ze sedmi řad každou sekundu —
	/// a protože pole roste ke stropu 90 000, cena rostla s dobou, co
	/// aplikace běží. Po pár hodinách to samo dělalo procenta systému
	/// a vypadalo to, že Winsent žere v klidu. Svelte 5 na změnu uvnitř
	/// pole reaguje, takže nová kopie kvůli překreslení potřeba není.
	///
	/// Ořezává se po dávkách, ne po jednom: `splice` z čela je taky
	/// průchod celým polem, a při stropu by běžel každou sekundu.
	const ODREZ_PO = 512;
	function push(arr, v) {
		arr.push(v);
		if (arr.length > CAP + ODREZ_PO) arr.splice(0, arr.length - CAP);
		return arr;
	}

	async function pollSystem() {
		// Skryté okno nesbírá vůbec. Utlumené časovače by jinak během
		// schování přidávaly vzorek zhruba jednou za minutu a graf by ten
		// úsek podle pravidla „mezera přes 30 s = neměřeno" vyšrafoval,
		// přestože služba měřila celou dobu. Po zobrazení se úsek doplní
		// z databáze služby (dohonHistorii), takže se nic neztratí — a
		// skryté UI zbytečně nebudí službu ani WebView.
		if (document.hidden) return;
		try {
			const s = await invoke('query_system');
			system = s;
			if (s.cpu_temp_c != null) cpuTeplotaMeri = true;
			error = '';
			const memPct = (s.mem_used_mb / Math.max(s.mem_total_mb, 1)) * 100;
			const sysPct = zatezSystemu([s.cpu_pct, memPct, s.gpu_pct]);
			const now = Math.floor(Date.now() / 1000);
			ts = push(ts, now);
			cpu = push(cpu, s.cpu_pct);
			mem = push(mem, memPct);
			sys = push(sys, sysPct);
			gpu = push(gpu, s.gpu_pct);
			down = push(down, s.net_rx_bps);
			up = push(up, s.net_tx_bps);
			pridejTeplotu('cpu', now, s.cpu_temp_c);
			pridejTeplotu('gpu', now, s.gpu?.temp_c);

			// Detail sekce: krátká historie jader + síťové špičky session.
			coresHist = (s.cores ?? []).map((v, i) => [
				...(coresHist[i] ?? []).slice(-59),
				v
			]);
			if (s.net_rx_bps > peakDown) peakDown = s.net_rx_bps;
			if (s.net_tx_bps > peakUp) peakUp = s.net_tx_bps;

			// Disky: per-disk série + celkový součet.
			let tot = 0;
			const nextSeries = { ...diskSeries };
			for (const d of s.disks ?? []) {
				tot += d.r_bps + d.w_bps;
				const cur = nextSeries[d.index] ?? { ts: [], r: [], w: [] };
				nextSeries[d.index] = {
					ts: push(cur.ts, now),
					r: push(cur.r, d.r_bps),
					w: push(cur.w, d.w_bps)
				};
			}
			diskSeries = nextSeries;
			diskTot = push(diskTot, tot);

			// Nepovede-li se, zkusí se s některým z dalších vzorků znovu.
			if (!historyLoaded && !historieBezi && now >= historieZnovu) loadHistory(s, now);
		} catch (e) {
			system = null;
			error = String(e);
		}
	}

	/// Kdy se okno schovalo do oznamovací oblasti (unix), nebo null.
	///
	/// Uspané webview časovače nezastaví úplně, jen je Chromium utlumí —
	/// za dobu schování jich pár přesto proběhne. Proto se při skrytém
	/// okně vůbec nesbírá (viz pollSystem): v řadě pak zůstane jedna
	/// čistá díra od posledního vzorku, kterou dohnání po probuzení
	/// zaplní z databáze. Okamžik schování je tu navíc kvůli dotazu, který
	/// odešel těsně před schováním a vrátil se až po něm.
	///
	/// Samotný okamžik schování nestačil: při tichém startu po přihlášení
	/// je webview uspané dřív, než se stránka načte, takže událost
	/// „schovalo se" nikdy nepřišla. Utlumené časovače pak hodiny
	/// přidávaly vzorek zhruba za minutu a graf celý ten úsek až do
	/// otevření okna vyšrafoval, přestože služba měřila celou dobu.
	let skrytoOd = null;

	/// Přeskládá úsek řady z toho, co má v databázi služba.
	///
	/// Dožene body, které se nenavzorkovaly (nebo navzorkovaly řídce),
	/// protože bylo okno schované. Služba měří dál, jen si to UI musí po
	/// probuzení dojít — bez toho zůstane v grafu vyšrafovaný pruh, který
	/// vypadá, jako by služba neběžela.
	let dohaniSe = false;
	async function dohonHistorii() {
		if (dohaniSe || !ts.length) return;
		const ted = Math.floor(Date.now() / 1000);
		// Od schování okna; když se okamžik nezachytil, aspoň od
		// posledního vzorku (starší chování).
		const od = Math.min(skrytoOd ?? Infinity, ts[ts.length - 1]);
		skrytoOd = null;
		// Pár sekund mezery je běžné škubnutí, ne díra.
		if (ted - od < 5) return;
		dohaniSe = true;
		try {
			const [body, dbody] = await Promise.all([
				invoke('query_system_history', { from: od + 1, to: ted }),
				invoke('query_disk_history', { from: od + 1, to: ted }).catch(() => [])
			]);
			prekresliUsek(od, ted, body, dbody);
		} catch {
			/* služba mimo — díra zůstane, ale to je pravda o stavu */
		}
		dohaniSe = false;
	}

	/// Nahradí úsek ⟨od, ted⟩ ve všech řadách daty ze služby.
	///
	/// Řada se skládá ze tří dílů: co je před úsekem, dotažená historie
	/// a živé vzorky, které dorazily, než odpověď doletěla. Ten poslední
	/// díl musí zůstat na konci — dotaz trvá desítky milisekund a
	/// vteřinový časovač mezitím klidně přidá vzorek s časem novějším,
	/// než má poslední bod historie.
	///
	/// Dřív se místo toho jen přidávalo za poslední vzorek a body starší
	/// než on se zahazovaly. Když se během čekání stihl přidat živý
	/// vzorek, zahodila se tím CELÁ dotažená historie a pruh zůstal
	/// vyšrafovaný napořád. Odsud to „občas" — záleželo na tom, co
	/// z těch dvou dorazilo dřív.
	function prekresliUsek(od, ted, body, dbody) {
		const total = Math.max(system?.mem_total_mb ?? 1, 1);
		const totByTs = new Map();
		const perDisk = {};
		for (const [t, idx, r, w] of dbody) {
			totByTs.set(t, (totByTs.get(t) ?? 0) + r + w);
			const cur = perDisk[idx] ?? { ts: [], r: [], w: [] };
			cur.ts.push(t);
			cur.r.push(r);
			cur.w.push(w);
			perDisk[idx] = cur;
		}

		const hTs = [], hCpu = [], hMem = [], hSys = [], hGpu = [], hDown = [], hUp = [], hTot = [];
		for (const p of body) {
			if (p.ts <= od || p.ts > ted) continue;
			const memPct = (p.mem_used_mb / total) * 100;
			hTs.push(p.ts);
			hCpu.push(p.cpu_pct);
			hMem.push(memPct);
			hSys.push(zatezSystemu([p.cpu_pct, memPct, p.gpu_pct]));
			hGpu.push(p.gpu_pct);
			hDown.push(p.net_rx_bps ?? 0);
			hUp.push(p.net_tx_bps ?? 0);
			hTot.push(totByTs.get(p.ts) ?? 0);
		}
		if (!hTs.length) return;

		const najdi = (pole, mez) => {
			const i = pole.findIndex((t) => t > mez);
			return i === -1 ? pole.length : i;
		};
		const i0 = najdi(ts, od);
		const i1 = najdi(ts, ted);
		// Ořez na strop se počítá jednou a platí pro všechny řady —
		// jinak by se rozešly indexy a tabulka pod grafem by u zámku
		// ukazovala hodnoty z jiného času.
		const rez = Math.max(0, i0 + hTs.length + (ts.length - i1) - CAP);
		const sloz = (pole, nove) => [...pole.slice(0, i0), ...nove, ...pole.slice(i1)].slice(rez);

		ts = sloz(ts, hTs);
		cpu = sloz(cpu, hCpu);
		mem = sloz(mem, hMem);
		sys = sloz(sys, hSys);
		gpu = sloz(gpu, hGpu);
		down = sloz(down, hDown);
		up = sloz(up, hUp);
		diskTot = sloz(diskTot, hTot);

		// Jednotlivé disky mají vlastní osu času, takže se stříhají
		// samostatně.
		if (dbody.length) {
			const merged = { ...diskSeries };
			for (const [idx, h] of Object.entries(perDisk)) {
				const cur = merged[idx] ?? { ts: [], r: [], w: [] };
				const j0 = najdi(cur.ts, od);
				const j1 = najdi(cur.ts, ted);
				merged[idx] = {
					ts: [...cur.ts.slice(0, j0), ...h.ts, ...cur.ts.slice(j1)],
					r: [...cur.r.slice(0, j0), ...h.r, ...cur.r.slice(j1)],
					w: [...cur.w.slice(0, j0), ...h.w, ...cur.w.slice(j1)]
				};
			}
			diskSeries = merged;
		}
	}

	async function loadHistory(s, now) {
		historieBezi = true;
		try {
			const points = await invoke('query_system_history', { from: now - 86400, to: now - 1 });
			historyLoaded = true;
			if (!points.length) return;
			const total = Math.max(s.mem_total_mb, 1);
			const hTs = [], hCpu = [], hMem = [], hSys = [], hGpu = [], hDown = [], hUp = [];
			for (const p of points) {
				const memPct = (p.mem_used_mb / total) * 100;
				hTs.push(p.ts);
				hCpu.push(p.cpu_pct);
				hMem.push(memPct);
				hSys.push(zatezSystemu([p.cpu_pct, memPct, p.gpu_pct]));
				hGpu.push(p.gpu_pct);
				hDown.push(p.net_rx_bps ?? 0);
				hUp.push(p.net_tx_bps ?? 0);
			}
			const cut = ts.length && hTs.length ? hTs.findIndex((t) => t >= ts[0]) : -1;
			const end = cut === -1 ? hTs.length : cut;
			ts = [...hTs.slice(0, end), ...ts];
			cpu = [...hCpu.slice(0, end), ...cpu];
			mem = [...hMem.slice(0, end), ...mem];
			sys = [...hSys.slice(0, end), ...sys];
			gpu = [...hGpu.slice(0, end), ...gpu];
			down = [...hDown.slice(0, end), ...down];
			up = [...hUp.slice(0, end), ...up];
			// diskTot zarovnáme s hlavní osou: součty z disk historie per ts.
			const totByTs = new Map();
			try {
				const dpts = await invoke('query_disk_history', { from: now - 86400, to: now - 1 });
				const series = {};
				for (const [t, idx, r, w] of dpts) {
					totByTs.set(t, (totByTs.get(t) ?? 0) + r + w);
					const cur = series[idx] ?? { ts: [], r: [], w: [] };
					cur.ts.push(t);
					cur.r.push(r);
					cur.w.push(w);
					series[idx] = cur;
				}
				// Prepend před živé body per disk.
				const merged = { ...diskSeries };
				for (const [idx, h] of Object.entries(series)) {
					const live = merged[idx] ?? { ts: [], r: [], w: [] };
					const c = live.ts.length ? h.ts.findIndex((t) => t >= live.ts[0]) : -1;
					const e = c === -1 ? h.ts.length : c;
					merged[idx] = {
						ts: [...h.ts.slice(0, e), ...live.ts],
						r: [...h.r.slice(0, e), ...live.r],
						w: [...h.w.slice(0, e), ...live.w]
					};
				}
				diskSeries = merged;
			} catch {
				// disk historie není fatální
			}
			diskTot = [...hTs.slice(0, end).map((t) => totByTs.get(t) ?? 0), ...diskTot];
		} catch {
			historieZnovu = now + 5;
		} finally {
			historieBezi = false;
		}
	}

	async function pollProcs() {
		if (document.hidden) return;
		try {
			procs = await invoke('query_procs');
		} catch {
			procs = [];
		}
		if (!histProcs) {
			refreshTable();
			pridejTop();
		}
		// Diagnostiku jen když je prázdno — jinak je to zbytečný dotaz.
		if (!procs.length) checkHealth();
		refreshIcons();
	}

	// ── Ikony aplikací (v2) ──
	// Cache identity_key → data URL. Ikonu extrahuje služba z .exe na
	// background vlákně; UI si ji vyžádá jednou a vykreslí na canvas.
	let iconUrls = $state({});
	// Klíče, ke kterým služba odpověděla „ikonu nemám" (třeba jen zatím).
	// AppIcon pak smí požádat hostitele o zálohu — logo balíčku,
	// DisplayIcon, zástupce, ikonu značky. Dorazí-li ikona od služby
	// později, má přednost.
	let bezIkony = $state({});
	const iconState = new Map(); // key → 'pending' | 'done' | počet neúspěchů

	function rgbaToUrl(icon) {
		const canvas = document.createElement('canvas');
		canvas.width = icon.w;
		canvas.height = icon.h;
		const ctx = canvas.getContext('2d');
		const img = ctx.createImageData(icon.w, icon.h);
		img.data.set(icon.rgba);
		ctx.putImageData(img, 0, 0);
		return canvas.toDataURL('image/png');
	}

	async function fetchIcon(key) {
		const st = iconState.get(key);
		if (st === 'pending' || st === 'done') return;
		if (typeof st === 'number' && st >= 6) return; // vzdáno po 6 pokusech
		iconState.set(key, 'pending');
		try {
			const icon = await invoke('query_icon', { identityKey: key });
			if (icon) {
				iconUrls = { ...iconUrls, [key]: rgbaToUrl(icon) };
				iconState.set(key, 'done');
			} else {
				// worker ji ještě nedodělal → povolit další pokus
				iconState.set(key, (typeof st === 'number' ? st : 0) + 1);
				bezIkony[key] = true;
			}
		} catch {
			iconState.set(key, (typeof st === 'number' ? st : 0) + 1);
			bezIkony[key] = true;
		}
	}

	function refreshIcons() {
		const keys = new Set();
		for (const p of procs) keys.add(p.identity_key ?? `name:${p.name}`);
		// I klíče z náhledu historie — ikony jsou v cache služby.
		for (const p of histProcs?.rows ?? []) {
			keys.add(p.identity_key ?? `name:${p.name}`);
		}
		for (const k of keys) if (!iconUrls[k]) fetchIcon(k);
	}

	// GPU procesu: pomlčka JEN tam, kde hodnota opravdu není — počítač
	// čítače GPU nemá (pak chybí i celkové GPU), nebo je vzorek historie
	// z doby před jejich ukládáním. Dřív se pomlčka psala i za nulu,
	// zatímco CPU vedle ukazovalo „0,0 %"; pomlčka v aplikaci znamená
	// „neměří se", takže to vypadalo, že u většiny aplikací GPU chybí.
	const gpuMeri = $derived(histProcs != null || system?.gpu_pct != null);
	const fmtGpu = (v) => (!gpuMeri || v == null ? '—' : `${cislo(v, 1)} %`);
	// VRAM procesu v MB; pomlčka = čítač není, nebo náhled historie.
	const fmtVram = (mb) => (mb == null ? '—' : fmtMem(mb * 1024 * 1024));

	// Barvy čísel v tabulce (barvaBunky v $lib/barvy.js): zastávky jako
	// graf, jen pod 55 % výchozí barva buňky a nula zešedlá.
	// Číselné buňky řádku (Sys … Vlákna) s textem i barvou — jedna
	// funkce pro aplikace, jejich procesy i plochý seznam, ať se tři
	// varianty řádku nerozejdou. Procenta pro barvu: zátěž přímo, paměť
	// a VRAM jako podíl z celku (stejně jako graf RAM); I/O a vlákna
	// žádný celek nemají, ty jen šednou v nule.
	function bunky(r, skupina) {
		const { pamet, vram } = podily(r);
		// Volba z Nastavení: nula jako pomlčka (zešedlá jako nula).
		const b = (text, pct) =>
			prefs.nulaJakoPomlcka && jeNula(text)
				? { text: '—', barva: 'var(--text-faint)' }
				: { text, barva: barvaBunky(text, pct) };
		return [
			b(`${cislo(r.sys_pct, 1)} %`, r.sys_pct),
			b(`${cislo(r.cpu_pct, 1)} %`, r.cpu_pct),
			b(fmtGpu(r.gpu_pct), r.gpu_pct),
			b(fmtVram(r.vram_mb), vram),
			b(fmtMem(r.ws_bytes), pamet),
			b(fmtBps(r.disk_bps), null),
			b(String(skupina ? r.threads || '—' : (r.threads ?? '—')), null)
		];
	}
	// Paměť a VRAM řádku jako procenta z celku (null = celek neznámý).
	function podily(r) {
		const pamet = (system?.mem_total_mb ?? 0) * 1024 * 1024;
		const vram = system?.gpu?.vram_total_mb;
		return {
			pamet: pamet > 0 ? (r.ws_bytes / pamet) * 100 : null,
			vram: r.vram_mb != null && vram ? (r.vram_mb / vram) * 100 : null
		};
	}
	// Tečka vlevo: nejvytíženější složka řádku, ne celková zátěž SYS.
	// Proces s SYS 33 %, který ale bere 90 % GPU, je pro grafiku červený
	// — a tečka to má říct, i když průměr vypadá klidně.
	function vrcholRadku(r) {
		const { pamet, vram } = podily(r);
		const v = [r.cpu_pct, r.gpu_pct, pamet, vram].filter((x) => x != null && !Number.isNaN(x));
		return v.length ? Math.max(...v) : r.sys_pct;
	}
	function fmtClock(unix) {
		return new Date(unix * 1000).toLocaleTimeString('cs-CZ');
	}

	// Klik mimo graf ruší zámek → zpět na živá data. Výjimka: klik
	// v listu (řazení, scroll) zamčený čas NESMÍ zrušit.
	function onWindowClick(e) {
		if (
			pinned != null &&
			!e.target.closest('.chart-card') &&
			!e.target.closest('.table-card')
		) {
			pinned = null;
		}
	}

	// Incidenty jako markery na časové ose (v3) — poll 1×/30 s stačí.
	let incidentMarkers = $state([]);
	async function pollIncidents() {
		if (document.hidden) return;
		try {
			const rows = await invoke('query_incidents', { limit: 100 });
			// `id` cestuje do markeru, aby klik na šipku vedl přesně na ten
			// incident, ne na seznam.
			incidentMarkers = rows.map((i) => ({ ts: i.ts, kind: i.kind, id: i.id }));
		} catch {
			// služba bez v3 — markery prostě nebudou
		}
	}

	// Deep-link z Programs a Network: ?hl=<identity_key> → zaskrolovat
	// na řádek a nechat ho zvýrazněný. Zvýraznění je trvalé, ne
	// problik: uživatel sem přišel s otázkou „který to je" a mezitím
	// se seznam každou sekundu překresluje a přeuspořádává. Stav žije
	// v komponentě, takže odchodem ze sekce zmizí sám.
	let hlKey = $state(null);
	/// Odkaz na jeden konkrétní proces (Dev tools → projekt): ?hl=…&pid=…
	/// zvýrazní ve skupině jen ten proces, ne všechny.
	let hlPid = $state(null);

	// S pid na řádek toho procesu (dítě skupiny, plochý seznam); když
	// proces mezitím skončil, aspoň na aplikaci. Skupina i její děti se
	// vykreslí v jednom kroku, takže stačí jeden pokus o oba.
	function scrollToHl(key, pid = null, tries = 0) {
		const el =
			(pid != null && document.querySelector(`[data-pid="${pid}"]`)) ||
			document.querySelector(`[data-idkey="${CSS.escape(key)}"]`);
		if (el) {
			el.scrollIntoView({ block: 'center', behavior: 'smooth' });
		} else if (tries < 20) {
			// data ještě nedoběhla — zkusit znovu
			setTimeout(() => scrollToHl(key, pid, tries + 1), 300);
		}
	}

	onMount(() => {
		const q = new URLSearchParams(window.location.search);
		const hl = q.get('hl');
		if (hl) {
			history.replaceState(null, '', '/tasks');
			hlKey = hl;
			const pid = Number(q.get('pid'));
			hlPid = Number.isInteger(pid) && pid > 0 ? pid : null;
			// Uživatel klikl na POČET procesů — chce vidět ty procesy,
			// ne zavřený řádek aplikace. Skupinu proto rovnou rozbalíme;
			// děti se zvýrazní spolu s ní. U jednoprocesové aplikace je
			// to bez efektu (řádek děti nemá).
			expanded = new Set([...expanded, hl]);
			scrollToHl(hl, hlPid);
		}
		loadStatics();
		pollSystem();
		pollProcs();
		pollIncidents();
		const t = setInterval(() => {
			pollSystem();
			pollProcs();
		}, 1000);
		const t2 = setInterval(pollIncidents, 30000);
		const t3 = setInterval(() => {
			nactiTop();
			nactiTeploty();
		}, 10000);
		// Probuzení okna: dohnat, co se mezitím nenavzorkovalo. Při
		// schování se zapamatuje čas — od něj se po probuzení celý úsek
		// přeskládá z databáze služby.
		const probuzeni = () => {
			if (document.visibilityState !== 'visible') {
				if (skrytoOd == null) skrytoOd = Math.floor(Date.now() / 1000);
				return;
			}
			dohonHistorii();
			pollSystem();
			pollProcs();
			pollIncidents();
			nactiTop();
			nactiTeploty();
		};
		document.addEventListener('visibilitychange', probuzeni);
		return () => {
			clearInterval(t);
			clearInterval(t2);
			clearInterval(t3);
			zniceno = true;
			clearTimeout(staticsTimer);
			clearTimeout(toastCas);
			document.removeEventListener('visibilitychange', probuzeni);
		};
	});

	const arrow = $derived(sortDir === -1 ? '↓' : '↑');

	// Popisek štítku „součást Windows" v Tasks. Výchozí text štítku mluví
	// o odinstalaci, tady jde o ukončení.
	const NEUKONCOVAT = 'Součást Windows — neukončovat';

	// ── Ukončení procesu (v7): plán → potvrzení → provedení. Nevratné,
	// takže vždy s dialogem; zamítnutí vrstvy se ukáže i s důvodem.
	let killPlan = $state(null); // { plan, target } | { deny, target }
	let killBusy = $state(false);
	let killToast = $state(null);
	let toastCas = null;
	// Nová hláška běží celou dobu; časovač předchozí ji nesmí zhasnout.
	function ukazToast(kind, text) {
		clearTimeout(toastCas);
		killToast = { kind, text };
		toastCas = setTimeout(() => (killToast = null), 4000);
	}
	// Zavřít jde, jen dokud ukončení neběží.
	const zavriKill = $derived(killBusy ? null : () => (killPlan = null));

	// Kontextové menu procesu.
	//
	// Pravý klik dřív rovnou otevíral dialog ukončení — jediná akce,
	// kterou řádek uměl. Teď je to nabídka a ukončení je jen jedna
	// z položek; první je vždycky „Co to je?".
	//
	// Co vyhledat: jméno image je konkrétnější než jméno aplikace
	// (`svchost.exe` řekne víc než `Windows`), ale samotné by u méně
	// známých procesů nestačilo — proto se přidává slovo „proces".
	// Kořen skupiny: proces, jehož rodič do skupiny nepatří.
	//
	// Služba umí ukončit jen strom JEDNOHO procesu (cíl a potomci podle
	// parent_pid), ne „všechny procesy téže aplikace". Dřív se posílal
	// children[0] — první podle zrovna zvoleného řazení, typicky renderer
	// bez potomků — a nabídka „Ukončit skupinu (8 procesů)" ukončila
	// jeden. Strom od jediného kořene pokryje celou skupinu; když kořenů
	// je víc (nezávislé instance) nebo rodič není známý, skupinu jedním
	// stromem ukončit nejde a nabídka to nesmí slibovat. Dřív se v tom
	// případě nabízel aspoň strom procesu, který se zrovna řadil první —
	// na skupině „Windows" tak „Ukončit proces se stromem" mířilo na
	// explorer nebo dwm a s nimi na všechno, co uživatel spustil.
	function korenSkupiny(g) {
		const deti = g?.children ?? [];
		if (!deti.length || deti.some((c) => c.parent_pid == null)) return null;
		const pidy = new Set(deti.map((c) => c.pid));
		const koreny = deti.filter((c) => c.parent_pid === c.pid || !pidy.has(c.parent_pid));
		return koreny.length === 1 ? koreny[0] : null;
	}

	// Položka ukončení v nabídce — nebo místo ní neaktivní řádek, proč
	// ukončit nejde. Co se ukončit nesmí, se NENABÍZÍ vůbec (ani jako
	// šedá „Ukončit"): vypadalo by to, že stačí jiný postup, a u procesu
	// Windows žádný správný postup neexistuje.
	function polozkaUkonceni(p, tree, g) {
		const app = p.app_name ?? '';
		const skupina = g && tree && g.children.length > 1;
		const koren = skupina ? korenSkupiny(g) : null;
		// Cíl ukončení: u skupiny s jedním kořenem kořen, jinak řádek sám.
		const cil = koren ?? p;
		// U skupiny rozhoduje nejpřísnější z jejích procesů — stačí jeden
		// kritický a strom se z UI nenabízí.
		const v = skupina
			? (g.ukonceni ?? nejprisnejsi(g.children.map((c) => c.ukonceni)))
			: (p.ukonceni ?? ukonceniProcesu(p));
		// Skupina Windows se jako celek neukončuje nikdy, i kdyby v ní
		// zrovna byl jen Poznámkový blok — ten jde zavřít z rozbalené
		// skupiny po jednom.
		if (
			skupina &&
			(g.key === 'os:windows' ||
				isSystemApp({ identity_key: g.key, display_name: g.app_name, publisher: g.publisher ?? '' }))
		) {
			return {
				duvod: 'procesy Windows — bez nich přestane fungovat část systému',
				polozka: { label: 'Součást Windows — Winsent ji neukončuje', icon: 'shield', disabled: true }
			};
		}
		if (v.trida === 'never') {
			return { duvod: v.duvod, polozka: { label: v.popisek, icon: 'shield', disabled: true } };
		}
		// Řádek z historie (bez času vzniku) kořen nemá nikdy — tam platí
		// obecné „jen u běžícího procesu" níž, ne tahle věta.
		if (skupina && !koren && cil.create_time) {
			return {
				duvod: '',
				polozka: {
					label: 'Skupinu najednou ukončit nejde',
					icon: 'info',
					disabled: true,
					hint: 'rozbal ji'
				}
			};
		}
		// Počet procesů do popisku nepatří: služba ukončí strom kořene podle
		// parent_pid, takže i potomky z jiných aplikací (hra spuštěná ze
		// Steamu je dítě steam.exe, terminály dětmi VS Code). „Ukončit
		// skupinu (12 procesů)" pak slibovalo dvanáct a plán jich měl víc.
		// Kolik a čeho přesně, ukáže až potvrzovací dialog z kroků plánu.
		return {
			duvod: '',
			polozka: {
				label: koren ? `Ukončit ${app || 'skupinu'} se stromem` : 'Ukončit proces',
				icon: 'kill',
				danger: true,
				// Bez času vzniku (řádek z historie) se ukončit nedá —
				// služba by proces neměla jak ověřit.
				disabled: !cil.create_time,
				hint: !cil.create_time ? 'jen u běžícího procesu' : v.trida === 'warn' ? v.duvod : '',
				run: () => askKill(cil, tree, koren ? g : null, v)
			}
		};
	}

	// Tlačítko „⋯" v řádku: stejná nabídka jako pravý klik. Klávesnice
	// souřadnice nemá, bere se proto místo tlačítka; fokus jde do nabídky
	// a po zavření zpátky.
	let navrat = null;
	async function menuTlacitkem(e, p, tree, g = null) {
		const btn = e.currentTarget;
		const klavesnici = e.detail === 0;
		const r = btn.getBoundingClientRect();
		menuProc(
			{
				preventDefault: () => e.preventDefault(),
				stopPropagation: () => e.stopPropagation(),
				clientX: r.left,
				clientY: r.bottom
			},
			p,
			tree,
			g
		);
		if (!klavesnici) return;
		await tick();
		navrat = btn;
		document.querySelector('[role="menu"] button:not(:disabled)')?.focus({ preventScroll: true });
	}
	$effect(() => {
		if (itemMenu.open || !navrat) return;
		navrat.focus({ preventScroll: true });
		navrat = null;
	});

	function menuProc(e, p, tree, g = null) {
		if (!p) return;
		const jmeno = p.name ?? '';
		const app = p.app_name ?? '';
		const { duvod, polozka } = polozkaUkonceni(p, tree, g);
		openMenu(e, {
			title: app && app !== jmeno ? `${app} — ${jmeno}` : jmeno,
			// Proč ukončit nejde, patří do hlavičky: řádek v nabídce je na
			// celou větu úzký (nápověda vpravo se ořízne). U procesu
			// Windows se tím ztratí jen vydavatel „Microsoft Windows",
			// který říká titulek tak jako tak.
			subtitle: duvod || (p.publisher ?? ''),
			hledat: [jmeno, app, p.publisher],
			kontext: 'proces',
			items: [
				polozka,
				oddelovac,
				akceKopirovat(jmeno, 'Kopírovat název procesu'),
				akceKopirovat(String(p.pid), `Kopírovat PID (${p.pid})`),
				{
					label: 'Najít v Programs',
					icon: 'app',
					disabled: !app,
					run: () => goto(`/programs?q=${encodeURIComponent(app)}`)
				},
				{
					label: 'Najít v Network',
					icon: 'web',
					disabled: !app,
					run: () => goto(`/network?q=${encodeURIComponent(app)}`)
				}
			]
		});
	}

	// PID kroku plánu. PlanStep nese jen text (tvar IPC se kvůli tomu
	// nemění), actor-proc ho ale vždy končí „(pid N)".
	function pidKroku(s) {
		const m = /\(pid (\d+)\)\s*$/.exec(s?.description ?? '');
		return m ? Number(m[1]) : null;
	}

	function jmenoKroku(s) {
		return (s?.description ?? '')
			.replace(/^ukončit (potomka )?/, '')
			.replace(/\s*\(pid \d+\)\s*$/, '');
	}

	// Kroky plánu, které ukončí proces mimo skupinu, ze které se ukončení
	// spouštělo. Bez skupiny (ukončení jednoho stromu) není s čím porovnat.
	function ciziKroky(plan, g) {
		if (!g || !plan?.steps) return [];
		const pidy = new Set((g.children ?? []).map((c) => c.pid));
		return plan.steps.filter((s) => {
			const pid = pidKroku(s);
			return !jePonechano(s) && pid != null && !pidy.has(pid);
		});
	}

	// Krok „ponechány: …" ukončení není: služba v něm vypisuje procesy ze
	// stromu, které neukončí (součást Windows — skončí samy s rodičem).
	// Nesmí se proto počítat mezi ukončené ani mezi „z jiných aplikací".
	function jePonechano(s) {
		return /^ponechán/i.test((s?.description ?? '').trim());
	}

	// `v` = verdikt z procesy.js; u služby od jiného výrobce nese dialog
	// navíc varování, že ukončením nic natrvalo nevypne.
	async function askKill(p, tree, g = null, v = null) {
		if (!p?.create_time) return;
		killBusy = true;
		try {
			// Čas vzniku je řetězec schválně: jako číslo by ho JavaScript
			// zaokrouhlil (FILETIME je nad 2⁵³) a služba by proces neuznala
			// za tentýž — ukončení pak selhalo na „recyklovaný PID".
			const r = await invoke('plan_kill', {
				pid: p.pid,
				createTime: String(p.create_time),
				tree
			});
			if (r.plan_id != null) {
				const cizi = ciziKroky(r, g);
				killPlan = {
					plan: r,
					target: p,
					tree,
					skupina: g ? g.app_name || p.name : null,
					// Indexy, ne objekty kroků: $state kroky obalí proxy a
					// Set s původními objekty by je pak nepoznal.
					cizi: new Set(cizi.map((s) => r.steps.indexOf(s))),
					ciziJmena: [...new Set(cizi.map(jmenoKroku))],
					varovani: v?.trida === 'warn' ? VAROVANI_SLUZBA : ''
				};
			} else killPlan = { deny: r, target: p, tree };
		} catch (e) {
			ukazToast('deny', String(e));
		}
		killBusy = false;
	}

	async function confirmKill() {
		if (!killPlan?.plan || killBusy) return;
		const { plan, target } = killPlan;
		killBusy = true;
		try {
			const r = await invoke('execute_plan', { planId: plan.plan_id });
			if (r.verdict === 'allow' && r.outcome === 'ok') ukazToast('ok', `${target.name} ukončen`);
			else ukazToast('deny', r.deny_reason ?? `nepodařilo se (${r.outcome})`);
		} catch (e) {
			ukazToast('deny', String(e));
		}
		killBusy = false;
		killPlan = null;
	}
</script>

<svelte:window onclick={onWindowClick} />

<!-- ── Ukončení procesu: plán → potvrzení (v7, T1) ── -->
{#if killPlan}
	<div
		class="kill-backdrop"
		role="presentation"
		onclick={() => zavriKill?.()}
	>
		<!-- svelte-ignore a11y_click_events_have_key_events -->
		<div
			class="kill-dialog"
			role="dialog"
			tabindex="-1"
			aria-label="Ukončení procesu"
			use:dialog={zavriKill}
			onclick={(e) => e.stopPropagation()}
		>
			{#if killPlan.deny}
				<h2>Nelze ukončit</h2>
				<p class="k-target">{killPlan.target.name} (pid {killPlan.target.pid})</p>
				<p class="k-deny">{killPlan.deny.deny_reason}</p>
				<div class="k-actions">
					<button class="k-btn" onclick={() => (killPlan = null)}>Zavřít</button>
				</div>
			{:else}
				<h2>
					Ukončit {killPlan.skupina
						? `${killPlan.skupina} se stromem`
						: killPlan.tree
							? 'proces se stromem'
							: 'proces'}?
				</h2>
				<p class="k-target">{killPlan.target.name} (pid {killPlan.target.pid})</p>
				{#if killPlan.cizi?.size}
					<!-- Strom kořene sahá i mimo skupinu (hra pod Steamem, terminál
					     pod editorem) — to musí být vidět dřív než seznam kroků. -->
					<p class="k-cizi">
						+ {pocet(killPlan.cizi.size, 'proces', 'procesy', 'procesů')} z jiných aplikací: {killPlan.ciziJmena.join(', ')}
					</p>
				{/if}
				<ul class="k-steps">
					{#each killPlan.plan.steps as s, i (i)}
						<li class:cizi={killPlan.cizi?.has(i)} class:ponechano={jePonechano(s)}>
							{s.description}
						</li>
					{/each}
				</ul>
				{#if killPlan.varovani}
					<p class="k-warn k-sluzba">{killPlan.varovani}</p>
				{/if}
				<p class="k-warn">Neuložená data se ztratí. Ukončení nejde vzít zpět.</p>
				<div class="k-actions">
					<button class="k-btn" disabled={killBusy} onclick={zavriKill}>Zrušit</button>
					<button class="k-btn danger" disabled={killBusy} onclick={confirmKill}>
						{killBusy
							? 'ukončuji…'
							: `Ukončit (${killPlan.plan.steps.filter((s) => !jePonechano(s)).length})`}
					</button>
				</div>
			{/if}
		</div>
	</div>
{/if}
{#if killToast}
	<div class="kill-toast {killToast.kind}">{killToast.text}</div>
{/if}

{#snippet sekce(osaGrafu = osa)}
	<SekceOsy
		osa={osaGrafu}
		body={top}
		ted={ts.at(-1) ?? null}
		ikony={iconUrls}
		co={coSekci.co}
		bajty={!!coSekci.bajty}
	/>
{/snippet}

{#snippet hlava(klic, text, trida, napoveda = undefined)}
	<th
		class={trida}
		class:serazeno={sortKey === klic}
		aria-sort={sortKey === klic && text ? (sortDir === 1 ? 'ascending' : 'descending') : undefined}
	>
		<button title={napoveda} aria-label={text ? undefined : 'Řadit podle Sys'} onclick={() => setSort(klic)}>
			{text}
			{#if text && sortKey === klic}{arrow}{/if}
		</button>
	</th>
{/snippet}

<div class="tasks">
	<!-- ── Hlavní časový graf ── -->
	<section class="card chart-card">
		<header class="card-head">
			<div class="head-left">
				<span class="label-tech">// systém</span>
				<div class="seg" use:posuvne>
					{#each modes as m (m.id)}
						<button class:active={mode === m.id} onclick={() => (mode = m.id)}>
							{m.label}
						</button>
					{/each}
				</div>
			</div>
			<div class="readouts value-mono">
				{#if focusIdx != null}
					<span class="readout"><span class="k">{pinned != null ? '⌖ ČAS' : 'ČAS'}</span><span class="v accent w-time">{fmtClock(ts[focusIdx])}</span></span>
					<span class="readout" class:sel={mode === 'sys'}><span class="k">SYS</span><span class="v w-pct"><Num value={sys[focusIdx]} suffix=" %" /></span></span>
					<span class="readout" class:sel={mode === 'cpu'}><span class="k">CPU</span><span class="v w-pct"><Num value={cpu[focusIdx]} suffix=" %" /></span></span>
					<span class="readout" class:sel={mode === 'ram'}><span class="k">RAM</span><span class="v w-pct"><Num value={mem[focusIdx]} suffix=" %" /></span></span>
					<span class="readout" class:sel={mode === 'gpu'}><span class="k">GPU</span><span class="v w-pct"><Num value={gpu[focusIdx]} suffix=" %" /></span></span>
					<span class="readout" class:sel={mode === 'disk'}><span class="k">DISK</span><span class="v w-bps"><Num value={diskTot[focusIdx]} format={fmtBps} /></span></span>
					<span class="readout" class:sel={mode === 'net'}><span class="k">↓</span><span class="v net-down w-bps"><Num value={down[focusIdx]} format={fmtBps} /></span></span>
					<span class="readout" class:sel={mode === 'net'}><span class="k">↑</span><span class="v net-up w-bps"><Num value={up[focusIdx]} format={fmtBps} /></span></span>
				{:else if system}
					<span class="readout" class:sel={mode === 'sys'}><span class="k">SYS</span><span class="v w-pct"><Num value={sys.at(-1)} suffix=" %" /></span></span>
					<span class="readout" class:sel={mode === 'cpu'}><span class="k">CPU</span><span class="v w-pct"><Num value={system.cpu_pct} suffix=" %" /></span></span>
					<span class="readout" class:sel={mode === 'ram'}><span class="k">RAM</span><span class="v w-ram"><Num value={system.mem_used_mb / 1024} suffix=" GB" /> / {cislo(system.mem_total_mb / 1024, 1)} GB</span></span>
					<span class="readout" class:sel={mode === 'gpu'}><span class="k">GPU</span><span class="v w-pct"><Num value={system.gpu_pct} suffix=" %" /></span></span>
					<span class="readout" class:sel={mode === 'disk'}><span class="k">DISK</span><span class="v w-bps"><Num value={diskTot.at(-1)} format={fmtBps} /></span></span>
					<span class="readout" class:sel={mode === 'net'}><span class="k">↓</span><span class="v net-down w-bps"><Num value={system.net_rx_bps} format={fmtBps} /></span></span>
					<span class="readout" class:sel={mode === 'net'}><span class="k">↑</span><span class="v net-up w-bps"><Num value={system.net_tx_bps} format={fmtBps} /></span></span>
					<span class="readout" title="Počet běžících procesů"><span class="k">PROCESY</span><span class="v w-cnt"><Num value={system.proc_count} decimals={0} /></span></span>
				{:else}
					<span class="readout"><span class="k">—</span></span>
				{/if}
			</div>
		</header>
		{#if mode === 'disk'}
			<!-- Každý disk zvlášť, osa a sekce pod ní jsou společné. -->
			{#if grafyDisku.length}
				<SadaGrafu
					grafy={grafyDisku}
					{osa}
					ted={ts.at(-1) ?? null}
					{pinned}
					vyska={grafyDisku.length === 1 ? 210 : 150}
					markers={incidentMarkers}
					onhover={(h) => (hover = h)}
					onpin={(t) => (pinned = t)}
					onmarker={(m) => m.id != null && goto('/incidents?id=' + m.id)}
				>
					{#snippet dole()}{@render sekce()}{/snippet}
				</SadaGrafu>
			{:else}
				<p class="stav-prazdno">{statics ? 'Žádné disky.' : 'Načítám disky…'}</p>
			{/if}
		{:else if mode === 'temp'}
			{#if grafyTeplot.length}
				<SadaGrafu
					grafy={grafyTeplot}
					osa={osaTeplot}
					ted={ts.at(-1) ?? null}
					{pinned}
					vyska={grafyTeplot.length === 1 ? 210 : grafyTeplot.length === 2 ? 150 : 112}
					markers={incidentMarkers}
					onhover={(h) => (hover = h)}
					onpin={(t) => (pinned = t)}
					onmarker={(m) => m.id != null && goto('/incidents?id=' + m.id)}
				>
					{#snippet dole()}{@render sekce(osaTeplot)}{/snippet}
				</SadaGrafu>
			{:else}
				{#if daemon.alive}
					<p class="stav-prazdno">Žádná součástka zatím teplotu nehlásí.</p>
				{:else}
					<p class="stav-chyba">Služba neběží, graf čeká na data.</p>
				{/if}
			{/if}
		{:else if mode === 'prehled' && (daemon.alive || ts.length > 0)}
			<SadaGrafu
				grafy={grafyPrehledu}
				{osa}
				ted={ts.at(-1) ?? null}
				{pinned}
				markers={incidentMarkers}
				onhover={(h) => (hover = h)}
				onpin={(t) => (pinned = t)}
				onmarker={(m) => m.id != null && goto("/incidents?id=" + m.id)}
			>
				{#snippet dole()}{@render sekce()}{/snippet}
			</SadaGrafu>
		{:else if daemon.alive || ts.length > 0}
			<div class="graf-obal">
			<LiveChart
				{osa}
				{ts}
				values={chartValues}
				values2={chartValues2}
				{mode}
				{pinned}
				markers={incidentMarkers}
				onhover={(h) => (hover = h)}
				onpin={(t) => (pinned = t)}
				onmarker={(m) => m.id != null && goto("/incidents?id=" + m.id)}
			/>
			{@render sekce()}
			</div>
		{:else}
			<p class="stav-chyba">{error || 'Služba neběží, graf čeká na data.'}</p>
		{/if}
	</section>

	<!-- ── Detail vybrané proměnné (mezi grafem a listem) ──
	     V Přehledu ne: hodnoty všech proměnných jsou přímo u grafů. -->
	{#if mode !== 'prehled'}
	<section class="card detail-card">
		<header class="card-head">
			<span class="label-tech">
				// detail / {modes.find((m) => m.id === mode)?.label}{detailName
					? ` — ${detailName}`
					: ''}
			</span>
			{#if pinned != null}
				<span class="label-tech past-badge">⌖ {fmtClock(pinned)}</span>
			{/if}
		</header>

		{#if mode === 'sys'}
			<!-- Dlaždice všech proměnných, barva podle využití -->
			<div class="tiles">
				<div class="tile">
					<span class="tile-head"><Cpu size={17} strokeWidth={1.75} /> <span class="label-tech">cpu</span></span>
					<span class="tile-val value-mono" style:color={colorForLoad(dCpuPct)}><Num value={dCpuPct} suffix=" %" /></span>
				</div>
				<div class="tile">
					<span class="tile-head"><MemoryStick size={17} strokeWidth={1.75} /> <span class="label-tech">ram</span></span>
					<span class="tile-val value-mono" style:color={colorForLoad(dMemPct)}><Num value={dMemPct} suffix=" %" /></span>
				</div>
				<div class="tile">
					<span class="tile-head"><Zap size={17} strokeWidth={1.75} /> <span class="label-tech">gpu</span></span>
					<span class="tile-val value-mono" style:color={colorForLoad(dGpuPct)}><Num value={dGpuPct} suffix=" %" /></span>
				</div>
				<div class="tile">
					<span class="tile-head"><HardDrive size={17} strokeWidth={1.75} /> <span class="label-tech">disk</span></span>
					<span class="tile-val value-mono"><Num value={dDiskTot} format={fmtBps} /></span>
				</div>
				<div class="tile">
					<span class="tile-head"><ArrowDown size={17} strokeWidth={1.75} /> <span class="label-tech">stahování</span></span>
					<span class="tile-val value-mono" style:color="var(--net-down)"><Num value={dDown} format={fmtBps} /></span>
				</div>
				<div class="tile">
					<span class="tile-head"><ArrowUp size={17} strokeWidth={1.75} /> <span class="label-tech">odesílání</span></span>
					<span class="tile-val value-mono" style:color="var(--net-up)"><Num value={dUp} format={fmtBps} /></span>
				</div>
			</div>
		{:else if mode === 'cpu'}
			<!-- Jádra s mini grafy. Sloupců je tolik, kolik se jich vejde;
			     výška roste s počtem jader, ať jsou vždycky vidět všechna. -->
			<div class="cores">
				{#each dCores as c, i (i)}
					<div class="core">
						<span class="label-tech core-name">C{i}</span>
						<span class="core-val value-mono" style:color={colorForLoad(c)}><Num value={c} decimals={0} suffix=" %" /></span>
						<div class="core-spark">
							<Sparkline
								values={pinned != null && pinnedCores
									? (pinnedCores.byCore[i] ?? [])
									: (coresHist[i] ?? [])}
								marker={pinned != null && pinnedCores ? pinnedCores.marker : null}
								height={22}
							/>
						</div>
					</div>
				{:else}
					<!-- Při zámku se na živá data nepadá (viz dCores), takže
					     prázdno tu znamená „pro ten čas nic není", ne čekání. -->
					<p class="empty-note label-tech">
						{pinned == null ? 'načítám jádra…' : 'pro vybraný čas nejsou data jader'}
					</p>
				{/each}
			</div>
			<!-- Doplňkové údaje (parita se Správcem úloh) -->
			<div class="tiles info-row">
				{#if cpuTeplotaMeri}
					<div class="tile">
						<span class="label-tech">teplota</span>
						<span class="tile-val value-mono" style:color={colorForTemp(dCpuTemp, 'cpu')}>
							<Num value={dCpuTemp} decimals={0} suffix=" °C" />
						</span>
					</div>
				{/if}
				<div class="tile">
					<span class="label-tech">takt</span>
					<span class="tile-val value-mono"><Num value={system?.cpu_clock_mhz} decimals={0} suffix=" MHz" /></span>
				</div>
				<div class="tile">
					<span class="label-tech">základní takt</span>
					<span class="tile-val value-mono">{statics?.cpu_base_mhz ? `${statics.cpu_base_mhz} MHz` : '—'}</span>
				</div>
				<div class="tile">
					<span class="label-tech">jádra / vlákna</span>
					<span class="tile-val value-mono">{statics ? `${statics.physical_cores} / ${statics.logical_cores}` : '—'}</span>
				</div>
				<div class="tile">
					<span class="label-tech">cache L1/L2/L3</span>
					<span class="tile-val value-mono">
						{statics
							? `${cislo(statics.l1_kb / 1024, 1)} / ${cislo(statics.l2_kb / 1024)} / ${cislo(statics.l3_kb / 1024)} MB`
							: '—'}
					</span>
				</div>
				<div class="tile">
					<span class="label-tech">vlákna celkem</span>
					<span class="tile-val value-mono"><Num value={system?.threads_total} decimals={0} /></span>
				</div>
				<div class="tile">
					<span class="label-tech">popisovače</span>
					<span class="tile-val value-mono"><Num value={system?.handles_total} decimals={0} /></span>
				</div>
				<div class="tile">
					<span class="label-tech">procesy</span>
					<span class="tile-val value-mono"><Num value={system?.proc_count} decimals={0} /></span>
				</div>
			</div>
		{:else if mode === 'ram'}
			<!-- Lineární využití + čísla + osazení modulů -->
			{#if system}
				{@const usedPct = dMemPct ?? 0}
				{@const usedGb = ((usedPct / 100) * system.mem_total_mb) / 1024}
				<div class="ram">
					<div class="ram-bar">
						<div
							class="ram-fill"
							style:width={`${usedPct}%`}
							style:background={colorForLoad(usedPct)}
						></div>
					</div>
					<!-- Vše v jednom řádku elementů (zalamuje se, nedělí se sekcemi) -->
					<div class="tiles">
						<div class="tile">
							<span class="label-tech">použito</span>
							<span class="tile-val value-mono" style:color={colorForLoad(usedPct)}><Num value={usedGb} suffix=" GB" /></span>
						</div>
						<div class="tile">
							<span class="label-tech">volno</span>
							<span class="tile-val value-mono"><Num value={system.mem_total_mb / 1024 - usedGb} suffix=" GB" /></span>
						</div>
						<div class="tile">
							<span class="label-tech">celkem</span>
							<span class="tile-val value-mono">{cislo(system.mem_total_mb / 1024, 1)} GB</span>
						</div>
						<div class="tile">
							<span class="label-tech">využití</span>
							<span class="tile-val value-mono" style:color={colorForLoad(usedPct)}><Num value={usedPct} suffix=" %" /></span>
						</div>
						<div class="tile">
							<span class="label-tech">sloty</span>
							<span class="tile-val value-mono">
								{statics ? `${statics.ram_modules.length} / ${statics.ram_slots || '?'}` : '—'}
							</span>
						</div>
						<!-- Klíč = index: desky občas hlásí stejný slot u více modulů
						     a duplicitní klíč by shodil celý render. -->
						{#each statics?.ram_modules ?? [] as m, mi (mi)}
							<div class="tile">
								<span class="label-tech">{m.slot || `slot ${mi + 1}`}</span>
								<!-- 0 = deska velikost nehlásí, ne „0 GB". -->
								<span class="tile-val value-mono">{m.size_mb ? `${cislo(m.size_mb / 1024)} GB` : '?'}</span>
								<span class="mod-sub label-tech">
									{m.configured_mts || m.speed_mts || '?'} MT/s
									{m.clock_mhz ? ` · ${m.clock_mhz} MHz` : ''}
									{m.manufacturer ? ` · ${m.manufacturer}` : ''}
								</span>
							</div>
						{/each}
					</div>
				</div>
			{/if}
		{:else if mode === 'gpu'}
			{#if dGpu}
				<!-- Mřížka kvůli zarovnání: řada enginů končí tam, kde horní
				     řada dlaždic (viz .gpu-mrizka). -->
				<div class="gpu-mrizka">
				<div class="tiles">
					<div class="tile">
						<span class="label-tech">teplota</span>
						<span class="tile-val value-mono" style:color={colorForTemp(dGpu.temp_c, 'gpu')}>
							<Num value={dGpu.temp_c} decimals={0} suffix=" °C" />
						</span>
					</div>
					<div class="tile">
						<span class="label-tech">ventilátor</span>
						<span class="tile-val value-mono"><Num value={dGpu.fan_rpm} decimals={0} suffix=" ot/min" /></span>
						<!-- Podřádky % podle ŽIVÉHO adaptéru jako enginy: historie
						     je nenese a bez nich by se při zámku času řada zmenšila. -->
						{#if system?.gpu?.fan_pct != null}
							<span class="mod-sub label-tech">{dGpu.fan_pct != null ? `${cislo(dGpu.fan_pct)} %` : '—'}</span>
						{/if}
					</div>
					<div class="tile">
						<span class="label-tech">vram</span>
						<span class="tile-val value-mono" style:color={dVramPct != null ? colorForLoad(dVramPct) : null}>
							{#if dGpu.vram_used_mb != null}
								<Num value={dGpu.vram_used_mb / 1024} suffix=" GB" /> / {cislo((dGpu.vram_total_mb ?? system?.gpu?.vram_total_mb ?? 0) / 1024)} GB
							{:else}—{/if}
						</span>
					</div>
					<div class="tile">
						<span class="label-tech">sdílená paměť</span>
						<span class="tile-val value-mono">
							{#if dGpu.shared_used_mb != null}
								<Num value={dGpu.shared_used_mb / 1024} suffix=" GB" />{dGpu.shared_total_mb ? ` / ${cislo(dGpu.shared_total_mb / 1024)} GB` : ''}
							{:else}—{/if}
						</span>
					</div>
					<div class="tile">
						<span class="label-tech">takt</span>
						<span class="tile-val value-mono"><Num value={dGpu.clock_mhz} decimals={0} suffix=" MHz" /></span>
					</div>
					<div class="tile">
						<span class="label-tech">spotřeba</span>
						<span class="tile-val value-mono">
							<!-- Bez wattů (AMD/Intel) je údajem samotné % limitu. -->
							{#if dGpu.power_w == null && dGpu.power_pct != null}
								<Num value={dGpu.power_pct} decimals={0} suffix=" % limitu" />
							{:else}
								<Num value={dGpu.power_w} decimals={0} suffix=" W" />
							{/if}
						</span>
						{#if system?.gpu?.power_w != null && system?.gpu?.power_pct != null}
							<span class="mod-sub label-tech">{dGpu.power_pct != null ? `${cislo(dGpu.power_pct)} % limitu` : '—'}</span>
						{/if}
					</div>
					<div class="tile">
						<span class="label-tech">využití</span>
						<span class="tile-val value-mono" style:color={colorForLoad(dGpuPct)}><Num value={dGpuPct} suffix=" %" /></span>
					</div>
				</div>
				{#if dGpuEnginy.length}
					<div class="gpu-oddelovac"></div>
					<div class="tiles gpu-enginy">
						{#each dGpuEnginy as [k, nazev] (k)}
							<div class="tile">
								<span class="label-tech">{nazev}</span>
								<span class="tile-val value-mono" style:color={colorForLoad(dGpu[k])}><Num value={dGpu[k]} suffix=" %" /></span>
							</div>
						{/each}
					</div>
				{/if}
				</div>
			{:else if pinned != null}
				<p class="empty-note label-tech">pro vybraný čas nejsou data gpu</p>
			{:else}
				<p class="empty-note label-tech">grafický ovladač nehlásí žádné údaje</p>
			{/if}
		{:else if mode === 'disk'}
			<!-- Per-disk rychlosti (při zámku z historie) -->
			<div class="tiles">
				{#each dDisks as d (d.index)}
					{@const model = statics?.disks?.find((x) => x.index === d.index)?.model}
					<div class="tile">
						<span class="label-tech">disk {d.index}{model ? ` · ${model}` : ''}</span>
						<span class="tile-val value-mono">
							<span class="net-down"><Num value={d.r_bps} format={fmtBps} /></span>
							<span class="tile-sep">/</span>
							<span class="net-up"><Num value={d.w_bps} format={fmtBps} /></span>
						</span>
					</div>
				{:else}
					<p class="empty-note label-tech">žádná data o discích</p>
				{/each}
			</div>
		{:else if mode === 'temp'}
			<div class="tiles">
				{#each grafyTeplot as g (g.id)}
					{@const t = teplotaCidla(g.cidlo)}
					{@const { min, max } = teploty[g.cidlo]}
					<div class="tile">
						<span class="label-tech">{jmenoCidla(g.cidlo)}</span>
						<span class="tile-val value-mono" style:color={barvaTermoText(t)}>
							<Num value={t} decimals={0} suffix=" °C" />
						</span>
						<span class="mod-sub label-tech">24 h: {cislo(min)}–{cislo(max)} °C</span>
					</div>
				{/each}
				{#if !teploty.cpu}
					<p class="empty-note label-tech">teplotu cpu ukáže až ovladač PawnIO (viz Hardware)</p>
				{/if}
			</div>
		{:else}
			<!-- Síť: aktuální + špičky za session -->
			<div class="tiles">
				<div class="tile">
					<span class="tile-head"><ArrowDown size={17} strokeWidth={1.75} /> <span class="label-tech">aktuálně</span></span>
					<span class="tile-val value-mono" style:color="var(--net-down)"><Num value={dDown} format={fmtBps} /></span>
				</div>
				<div class="tile">
					<span class="tile-head"><ArrowUp size={17} strokeWidth={1.75} /> <span class="label-tech">aktuálně</span></span>
					<span class="tile-val value-mono" style:color="var(--net-up)"><Num value={dUp} format={fmtBps} /></span>
				</div>
				<div class="tile">
					<span class="tile-head"><ArrowDown size={17} strokeWidth={1.75} /> <span class="label-tech">špička</span></span>
					<span class="tile-val value-mono" style:color="var(--net-down)"><Num value={peakDown} format={fmtBps} /></span>
				</div>
				<div class="tile">
					<span class="tile-head"><ArrowUp size={17} strokeWidth={1.75} /> <span class="label-tech">špička</span></span>
					<span class="tile-val value-mono" style:color="var(--net-up)"><Num value={peakUp} format={fmtBps} /></span>
				</div>
			</div>
		{/if}
	</section>
	{/if}

	<!-- ── Tabulka procesů ── -->
	<section class="card table-card">
		<header class="card-head">
			<span class="label-tech">// procesy</span>
			<div class="table-tools">
				{#if histProcs}
					<span class="label-tech past-badge">
						● stav z {fmtClock(histProcs.ts)} — zámek zrušíš klikem mimo graf
					</span>
				{/if}
				<div class="filter">
					<Search size={14} />
					<input placeholder="hledat název nebo PID…" bind:value={filter} />
				</div>
				<!-- Přepínač: seskupené aplikace / plochý seznam procesů.
				     Přepnutí přerovná hned — aplikace a procesy se řadí
				     podle jiných čísel a čekat na další reorder by
				     znamenalo pár sekund viditelně špatného pořadí. -->
				<div class="seg" use:posuvne>
					<button
						class:active={viewMode === 'apps'}
						onclick={() => {
							viewMode = 'apps';
							resort();
						}}
					>
						Aplikace
					</button>
					<button
						class:active={viewMode === 'procs'}
						onclick={() => {
							viewMode = 'procs';
							resort();
						}}
					>
						Procesy
					</button>
				</div>
			</div>
		</header>
		<div class="table-wrap">
			<table>
				<!-- Pevné šířky sloupců — hodnoty se neposouvají podle textu. -->
				<!-- name pevná, vydavatel jediný pružný (flex) → přisedne
				     blíž k názvu a má prostor i pro delší podpisy. -->
				<colgroup>
					<col style="width: 26px" />
					<col style="width: 1px; white-space: nowrap" />
					<col style="width: 100%" />
					<col style="width: 66px" />
					<col style="width: 62px" />
					<col style="width: 62px" />
					<col style="width: 62px" />
					<col style="width: 92px" />
					<col style="width: 92px" />
					<col style="width: 96px" />
					<col style="width: 62px" />
				</colgroup>
				<thead>
					<tr>
						{@render hlava('sys_pct', '', 't-dot', 'Barva tečky = nejvytíženější složka (CPU, GPU, paměť, VRAM). Klik řadí podle SYS.')}
						{@render hlava('name', viewMode === 'apps' ? 'Aplikace' : 'Proces', 't-name')}
						{@render hlava('publisher', 'Vydavatel', 't-pub')}
						<!-- PID má proces, ne aplikace: v seskupeném pohledu podle
						     něj řadit nejde. -->
						{#if viewMode === 'apps'}
							<th class="t-num dead">PID</th>
						{:else}
							{@render hlava('pid', 'PID', 't-num')}
						{/if}
						{@render hlava('sys_pct', 'Sys', 't-num')}
						{@render hlava('cpu_pct', 'CPU', 't-num')}
						{@render hlava('gpu_pct', 'GPU', 't-num', 'Využití GPU procesem')}
						{@render hlava('vram_mb', 'VRAM', 't-num', 'Paměť grafické karty, kterou proces drží. Sdílená se počítá u každého procesu, takže součet může být vyšší než skutečnost. V historii není.')}
						{@render hlava('ws_bytes', 'Paměť', 't-num')}
						{@render hlava('disk_bps', 'I/O', 't-num', 'Všechno čtení a zápis procesu, nejen na disk')}
						{@render hlava('threads', 'Vlákna', 't-num')}
					</tr>
				</thead>
				<tbody>
					{#if viewMode === 'apps'}
						{#each groups as g (g.key)}
							{@const single = g.children.length === 1}
							{@const open = expanded.has(g.key)}
							<tr class="grp" data-idkey={g.key} data-pid={single ? g.children[0].pid : undefined} class:hl={hlKey === g.key} class:clickable={!single} onclick={(e) => !single && toggleGroup(g.key, e.currentTarget)} oncontextmenu={(e) => menuProc(e, g.children[0], !single, g)}>
								<td class="t-dot">
									<span
										class="load-dot"
										style:background={colorForLoad(vrcholRadku(g))}
										style:box-shadow={`0 0 5px ${colorForLoad(vrcholRadku(g))}`}
									></span>
								</td>
								<td class="t-name">
									<span class="tw">
										<AppIcon
											src={iconUrls[g.key]}
											name={g.app_name}
											size={22}
											klic={g.identita}
											exe={single ? g.children[0].name : ''}
											pid={histProcs ? 0 : (g.children[0]?.pid ?? 0)}
											zaloha={!!bezIkony[g.key]}
										/>
										<span class="app-name" class:guess={g.confidence === 'guess'}>{g.app_name}</span>
										<!-- Štítek i podle verdiktu ukončení: štítek a nabídka
										     nesmí o téže skupině říkat každý něco jiného. -->
										{#if g.ukonceni?.windows || isSystemApp({ identity_key: g.key, display_name: g.app_name, publisher: g.publisher ?? "" })}<SystemBadge compact title={NEUKONCOVAT} />{/if}
										{#if g.protection === 'critical'}
											<Lock class="lock-ico" size={14} strokeWidth={2} />
										{/if}
										{#if !single}
											<span class="count label-tech">{g.children.length}×</span>
											<button
												class="caret"
												class:open={open && zavirana !== g.key}
												aria-label="Procesy aplikace"
												aria-expanded={open && zavirana !== g.key}
												onclick={(e) => {
													e.stopPropagation();
													toggleGroup(g.key, e.currentTarget.closest('tr'));
												}}><ChevronRight size={14} strokeWidth={2.25} /></button>
										{/if}
									</span>
								</td>
								<td class="t-pub" title={g.publisher ?? ''}>
									{#if g.publisher}<span class="pub label-tech">{g.publisher}</span>{/if}
									<button class="dalsi" aria-label="Akce" onclick={(e) => menuTlacitkem(e, g.children[0], !single, g)}>⋯</button>
								</td>
								<td class="t-num value-mono">{single ? g.children[0].pid : ''}</td>
								{#each bunky(g, true) as b, i (i)}
									<td class="t-num value-mono" style:color={b.barva}>{b.text}</td>
								{/each}
							</tr>
							{#if !single && open}
								{#each g.children as p (p.pid)}
									<tr class="child" data-pid={p.pid} class:hl={hlKey === g.key && (hlPid == null || hlPid === p.pid)} class:crit={p.protection === "critical"} oncontextmenu={(e) => menuProc(e, p, false)}>
										<!-- Tečka i u procesu ve stromu, jako v plochém
										     seznamu: rozbalená skupina má ukázat, který
										     z procesů ji táhne. Odsazení zůstává na jménu. -->
										<td class="t-dot">
											<span
												class="load-dot"
												style:background={colorForLoad(vrcholRadku(p))}
												style:box-shadow={`0 0 5px ${colorForLoad(vrcholRadku(p))}`}
											></span>
										</td>
										<td class="t-name child-name">
											{p.name}
											<!-- Štítek i u procesu ve skupině: ve skupině
											     aplikace může být jen jeden proces, který
											     se ukončit nesmí, a ten musí být vidět. -->
											{#if p.ukonceni?.windows}<SystemBadge compact title={NEUKONCOVAT} />{/if}
										</td>
										<td class="t-pub">
											<button class="dalsi" aria-label="Akce" onclick={(e) => menuTlacitkem(e, p, false)}>⋯</button>
										</td>
										<td class="t-num value-mono">{p.pid}</td>
										{#each bunky(p, false) as b, i (i)}
											<td class="t-num value-mono" style:color={b.barva}>{b.text}</td>
										{/each}
									</tr>
								{/each}
							{/if}
						{:else}
							<tr>
								<td colspan="11" class="empty label-tech">
									{emptyWhy}
								</td>
							</tr>
						{/each}
					{:else}
						<!-- Plochý seznam procesů (původní view) -->
						{#each visibleRows as p (p.pid)}
							<tr data-idkey={p.identity_key} data-pid={p.pid} class:hl={hlKey === p.identity_key && (hlPid == null || hlPid === p.pid)} oncontextmenu={(e) => menuProc(e, p, false)}>
								<td class="t-dot">
									<span
										class="load-dot"
										style:background={colorForLoad(vrcholRadku(p))}
										style:box-shadow={`0 0 5px ${colorForLoad(vrcholRadku(p))}`}
									></span>
								</td>
								<td class="t-name">
									<span class="tw">
										<AppIcon
											src={iconUrls[p.identity_key]}
											name={p.name}
											size={16}
											klic={p.identita}
											exe={p.name}
											pid={histProcs ? 0 : p.pid}
											zaloha={!!bezIkony[p.identity_key]}
										/>
										<span class="app-name">{p.name}</span>
										{#if p.ukonceni?.windows}<SystemBadge compact title={NEUKONCOVAT} />{/if}
										{#if p.protection === 'critical'}
											<Lock class="lock-ico" size={14} strokeWidth={2} />
										{/if}
									</span>
								</td>
								<td class="t-pub" title={p.publisher ?? ''}>
									{#if p.publisher}<span class="pub label-tech">{p.publisher}</span>{/if}
									<button class="dalsi" aria-label="Akce" onclick={(e) => menuTlacitkem(e, p, false)}>⋯</button>
								</td>
								<td class="t-num value-mono">{p.pid}</td>
								{#each bunky(p, false) as b, i (i)}
									<td class="t-num value-mono" style:color={b.barva}>{b.text}</td>
								{/each}
							</tr>
						{:else}
							<tr>
								<td colspan="11" class="empty label-tech">
									{emptyWhy}
								</td>
							</tr>
						{/each}
					{/if}
				</tbody>
			</table>
		</div>
	</section>
</div>

<style>
	.tasks {
		display: flex;
		flex-direction: column;
		gap: 1rem;
		/* min-height místo height: v režimu Disk je grafů víc a stránka
		   se poscrolluje — list procesů nesmí zkolabovat na nulu. */
		min-height: 100%;
	}
	.chart-card,
	.detail-card {
		flex-shrink: 0;
	}

	.card {
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: var(--radius-lg);
		padding: 0.9rem 1rem;
	}
	.card-head {
		display: flex;
		align-items: center;
		justify-content: space-between;
		margin-bottom: 0.7rem;
		min-height: 26px;
	}
	/* Když se hodnoty vedle přepínače nevejdou, jdou na vlastní řádek. */
	.chart-card .card-head {
		flex-wrap: wrap;
		row-gap: 0.4rem;
	}
	.chart-card .readouts {
		margin-left: auto;
	}
	/* Přepínač se nesmí ořezat — zalomí se raději hodnoty vpravo. */
	.head-left {
		display: flex;
		flex: none;
		align-items: center;
		gap: 1rem;
		margin-right: 1rem;
	}

	.graf-obal {
		position: relative;
	}

	.readouts {
		display: flex;
		gap: 1rem;
		font-size: var(--fs-xs);
		flex-wrap: wrap;
		justify-content: flex-end;
	}
	.readout {
		padding: 0.15rem 0.4rem;
		border-radius: var(--radius-sm);
		border: 1px solid transparent;
	}
	.readout .k {
		color: var(--text-faint);
		margin-right: 0.35rem;
		font-size: var(--fs-2xs);
	}
	.readout .v {
		color: var(--text-dim);
		display: inline-block;
		text-align: right;
	}
	/* Zamčené šířky — hodnoty nemění pozici podle délky textu. */
	.v.w-pct {
		min-width: 4.4em;
	}
	.v.w-bps {
		min-width: 6.4em;
	}
	.v.w-ram {
		min-width: 9.5em;
	}
	.v.w-time {
		min-width: 5.2em;
	}
	.v.w-cnt {
		min-width: 2.6em;
	}
	/* Zvýraznění právě zobrazované proměnné grafu */
	.readout.sel {
		border-color: var(--border-strong);
		background: var(--surface-hover);
	}
	.readout.sel .v {
		color: var(--accent);
	}
	.readout.sel .k {
		color: var(--text-dim);
	}
	.readout .v.accent {
		color: var(--accent);
	}
	.readout .v.net-down {
		color: var(--net-down);
	}
	.readout .v.net-up {
		color: var(--net-up);
	}

	.past-badge {
		color: var(--warn);
	}
	.table-tools {
		display: flex;
		align-items: center;
		gap: 1rem;
	}
	.filter {
		width: 210px;
	}

	/* ── detail sekce ── */
	.tiles {
		display: flex;
		gap: 0.7rem;
		flex-wrap: wrap;
	}
	.tile {
		display: flex;
		flex-direction: column;
		gap: 0.3rem;
		min-width: 128px;
		padding: 0.6rem 0.85rem;
		border: 1px dotted var(--border-strong);
		border-radius: var(--radius);
	}
	.tile-head {
		display: flex;
		align-items: center;
		gap: 0.4rem;
		color: var(--text-faint);
	}
	.tile-val {
		font-size: 1.12rem;
	}

	.cores {
		display: grid;
		/* Dva sloupce jako vždycky — grafy se nesahaly.
		   Změnil se jen obal: dřív měl pevný strop 190 px a vlastní
		   scroll, takže na procesoru s víc jádry jich byla vidět jen
		   část. Teď roste do výšky a jsou vidět všechna. */
		grid-template-columns: 1fr 1fr;
		gap: 0.25rem 1.6rem;
	}
	.core {
		display: flex;
		align-items: center;
		gap: 0.6rem;
	}
	.core-name {
		width: 30px;
		flex-shrink: 0;
	}
	.core-val {
		width: 52px;
		flex-shrink: 0;
		text-align: right;
		font-size: var(--fs-md);
	}
	.core-spark {
		flex: 1;
		min-width: 0;
	}

	.ram-bar {
		height: 8px;
		border-radius: 4px;
		background: var(--surface-hover);
		overflow: hidden;
		margin-bottom: 0.8rem;
	}
	.ram-fill {
		height: 100%;
		border-radius: 4px;
	}

	.empty-note {
		margin: 0.3rem 0;
	}
	.info-row {
		margin-top: 0.8rem;
		padding-top: 0.8rem;
		border-top: 1px dotted var(--border-strong);
	}
	/* Detail GPU: řada enginů má stejnou šířku jako horní řada dlaždic.
	   První sloupec mřížky se přizpůsobí horní řadě (fit-content, při
	   úzkém okně nejvýš celá šířka) a dlaždice enginů ho rovným dílem
	   vyplní. Oddělovač jde přes celou šířku jako u ostatních detailů. */
	.gpu-mrizka {
		display: grid;
		grid-template-columns: fit-content(100%) 1fr;
	}
	.gpu-mrizka > .tiles {
		grid-column: 1;
	}
	.gpu-oddelovac {
		grid-column: 1 / -1;
		margin-top: 0.8rem;
		border-top: 1px dotted var(--border-strong);
	}
	.gpu-enginy {
		padding-top: 0.8rem;
	}
	.gpu-enginy > .tile {
		flex: 1 1 0;
	}
	.mod-sub {
		text-transform: none;
		letter-spacing: 0.02em;
	}
	.tile-sep {
		color: var(--text-faint);
		margin: 0 0.2rem;
	}
	.net-down {
		color: var(--net-down);
	}
	.net-up {
		color: var(--net-up);
	}

	/* ── per-disk grafy (režim Disk) ── */
	/* ── tabulka (bez CSS přechodů — výkon při 200+ řádcích) ── */
	.table-card {
		flex: 1;
		display: flex;
		flex-direction: column;
		/* Vždy viditelný — i pod více disk grafy. */
		min-height: 280px;
		padding-bottom: 0;
	}
	.table-wrap {
		flex: 1;
		overflow-y: auto;
		min-height: 0;
		margin: 0 -1rem;
		container: tabulka / inline-size;
	}
	table {
		--mezera: 1rem;
		width: 100%;
		/* separate: bordery drží u buněk i při sticky hlavičce — jinak
		   se tečkovaná linka při scrollu na místech ztrácela */
		border-collapse: separate;
		border-spacing: 0;
		/* auto + colgroup: číselné sloupce mají pevnou šířku, název si
		   vezme co potřebuje a vydavatel se posune podle nejdelšího
		   řádku — nikdy nesmí zmizet počet procesů ani šipka */
		table-layout: auto;
		font-size: var(--fs-lg);
	}
	thead th {
		position: sticky;
		top: 0;
		/* Nad tlačítkem „⋯" v řádcích. */
		z-index: 1;
		background: var(--raised);
		text-align: left;
		font-family: var(--font-mono);
		font-size: var(--fs-2xs);
		text-transform: uppercase;
		letter-spacing: 0.08em;
		font-weight: 400;
		color: var(--text-faint);
		padding: 0;
		white-space: nowrap;
	}
	/* Tlačítko vyplní celou hlavičku, klikat jde všude jako dřív. */
	thead th button {
		display: block;
		width: 100%;
		padding: 0.45rem var(--mezera);
		border: 0;
		background: none;
		color: inherit;
		font: inherit;
		letter-spacing: inherit;
		text-transform: inherit;
		text-align: inherit;
		cursor: pointer;
	}
	thead th.t-dot button {
		position: absolute;
		inset: 0;
	}
	/* Sloupec, podle kterého v tomhle pohledu nelze řadit. */
	thead th.dead {
		padding: 0.45rem var(--mezera);
		opacity: 0.5;
	}
	thead th.dead:hover {
		color: var(--text-faint);
	}
	thead th:hover {
		color: var(--text-dim);
	}
	/* Sloupec, podle kterého se teď řadí — bíle, ať je vidět bez hledání
	   šipky. */
	thead th.serazeno,
	thead th.serazeno:hover {
		color: var(--text);
	}
	td {
		padding: 0.34rem var(--mezera);
		border-bottom: 1px solid var(--border);
		color: var(--text-dim);
		white-space: nowrap;
	}
	tbody tr:hover td {
		background: var(--surface);
		color: var(--text);
	}
	.t-dot {
		width: 26px;
		padding-right: 0 !important;
	}

	/* ── strom aplikace → procesy (v2) ── */
	.grp.clickable {
		cursor: pointer;
	}
	.grp td.t-name {
		color: var(--text);
	}
	.tw {
		display: flex;
		align-items: center;
		gap: 0.45rem;
		min-width: 0;
	}
	/* Ořez jen jména; ostatní prvky řádku se nesmí zmenšit ani zmizet. */
	.tw .app-name {
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.tw .count,
	.tw .caret,
	.tw :global(.lock-ico),
	.tw :global(.sysb) {
		flex: none;
	}
	/* Caret až za názvem — rozbalovací šipka aplikace. */
	.caret {
		display: inline-flex;
		align-items: center;
		color: var(--text-faint);
		transition: transform 130ms ease-out;
		flex-shrink: 0;
		padding: 0;
		border: 0;
		background: none;
		cursor: pointer;
	}
	.caret.open {
		transform: rotate(90deg);
	}
	/* Řádek aplikace (jen seskupený) — o něco větší ikona (AppIcon
	   size 22) i název. */
	.grp .app-name {
		font-size: 1.02rem;
	}
	.app-name {
		font-weight: 500;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	/* Guess/path identita — tečkovaný podtrh (SPEC 4.4). */
	.app-name.guess {
		text-decoration: underline dotted var(--text-faint);
		text-underline-offset: 3px;
	}
	.count {
		color: var(--text-faint);
		flex-shrink: 0;
	}
	/* Vydavatel — vlastní sloupec, zarovnaný napříč řádky. */
	.t-pub {
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	/* Bez stropu by sloupec roztáhl nejdelší název a tabulka by přetekla. */
	td.t-pub {
		position: relative;
		max-width: 0;
	}
	.pub {
		color: var(--text-faint);
		text-transform: none;
		letter-spacing: 0.01em;
	}
	.dalsi {
		position: absolute;
		top: 50%;
		right: 4px;
		transform: translateY(-50%);
		padding: 0 6px;
		border: 1px solid var(--border-strong);
		border-radius: var(--radius-sm);
		background: var(--panel-solid);
		color: var(--text);
		font: inherit;
		line-height: 1.3;
		cursor: pointer;
		opacity: 0;
	}
	tr:hover .dalsi,
	.dalsi:focus-visible {
		opacity: 1;
	}
	/* Zámek kritického procesu — Lucide ikona, žlutě. */
	:global(.lock-ico) {
		color: var(--warn);
		flex-shrink: 0;
	}
	/* Kritické procesy: šedě (SPEC 9.4). */
	.grp .app-name,
	.child.crit td {
		color: var(--text);
	}
	tr.child td {
		background: rgba(255, 255, 255, 0.012);
	}
	.child-name {
		padding-left: 2.2rem !important;
		color: var(--text-dim) !important;
	}
	.child.crit .child-name {
		color: var(--text-faint) !important;
	}
	.load-dot {
		display: inline-block;
		width: 7px;
		height: 7px;
		border-radius: 50%;
		vertical-align: middle;
	}
	/* Buňka se NEOŘEZÁVÁ — ořez patří jen textu jména (.app-name),
	   aby zámek, počet procesů a šipka zůstaly vždy vidět.
	   width: 1px + nowrap = sloupec se stáhne na obsah, takže
	   vydavatel začíná hned za nejdelším názvem, ne dál. */
	.t-name {
		white-space: nowrap;
		max-width: 520px;
	}
	td.t-name {
		color: var(--text);
	}
	.t-num {
		text-align: right;
	}
	th.t-num {
		text-align: right;
	}
	/* Užší okno: čísla musí zůstat vidět bez posouvání do strany.
	   Místo pouští nejdřív mezery, pak vlákna a text vydavatele (jeho
	   sloupec drží tlačítko „⋯"), nakonec VRAM. */
	@container tabulka (max-width: 1340px) {
		table {
			--mezera: 0.45rem;
		}
		.t-name {
			max-width: max(170px, min(520px, 100cqw - 720px));
		}
		tr > :last-child {
			padding-right: 1rem;
		}
	}
	@container tabulka (max-width: 1000px) {
		.t-name {
			max-width: max(170px, 100cqw - 590px);
		}
		tr > :nth-child(11),
		col:nth-child(11),
		.pub,
		.t-pub :global(button:not(.dalsi)) {
			display: none;
		}
	}
	@container tabulka (max-width: 760px) {
		.t-name {
			max-width: max(150px, 100cqw - 480px);
		}
		tr > :nth-child(8),
		col:nth-child(8) {
			display: none;
		}
	}
	.empty {
		text-align: center;
		padding: 2rem 0;
	}

	/* Zvýraznění řádku po deep-linku z Programs / Network (?hl=…).
	   Drží, dokud je uživatel v Tasks — třída visí na datech, ne na DOM
	   uzlu, takže ji přerovnání ani filtr neshodí.

	   10 % --ok je vědomě málo: tečka zátěže (.load-dot) je u klidných
	   procesů plná zelená s glow, takže se od desetiprocentního nádechu
	   pozadí zřetelně odliší. Text se zároveň zvedá z --text-dim na
	   --text, aby zvýrazněný řádek nebyl jen barevný, ale i čitelnější. */
	tbody tr.hl > td {
		background: color-mix(in srgb, var(--ok) 10%, transparent);
		color: var(--text);
	}
	/* Hover musí být cítit i na zvýrazněném řádku. `tbody tr:hover td`
	   má stejnou specifičnost jako pravidlo výše, proto explicitně. */
	tbody tr.hl:hover > td {
		background: color-mix(in srgb, var(--ok) 16%, transparent);
	}

	/* Potvrzení ukončení procesu (v7, T1 — nevratná akce). */
	.kill-backdrop {
		position: fixed;
		inset: 0;
		background: var(--backdrop);
		display: grid;
		place-items: center;
		z-index: 100;
	}
	.kill-dialog {
		width: min(560px, 92vw);
		background: var(--panel-solid);
		border: 1px solid var(--border-strong);
		border-radius: var(--radius-lg);
		padding: 20px 22px;
		box-shadow: 0 24px 60px rgba(0, 0, 0, 0.5);
	}
	.kill-dialog h2 {
		font-size: 1.05rem;
		font-weight: 600;
		margin-bottom: 4px;
	}
	.k-target {
		font-family: var(--font-mono);
		font-size: var(--fs-lg);
		color: var(--text-dim);
		margin-bottom: 12px;
	}
	.k-steps {
		list-style: none;
		margin: 0 0 12px;
		padding: 10px 12px;
		max-height: 34vh;
		overflow-y: auto;
		background: var(--panel);
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		font-size: var(--fs-lg);
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	.k-warn {
		font-size: var(--fs-md);
		color: var(--warn);
		margin-bottom: 14px;
	}
	/* Varování u služby je obsahové (co se stane potom), ne obecná
	   poučka — proto výraznější než řádek pod ním a hned nad ním. */
	.k-warn.k-sluzba {
		font-size: var(--fs-lg);
		margin-bottom: 6px;
	}
	.k-cizi {
		font-size: var(--fs-lg);
		color: var(--danger);
		font-weight: 600;
		margin-bottom: 10px;
	}
	.k-steps li.cizi {
		color: var(--danger);
	}
	/* Procesy, které služba ze stromu vynechá — informace, ne krok. */
	.k-steps li.ponechano {
		color: var(--text-faint);
	}
	.k-deny {
		font-size: var(--fs-xl);
		color: var(--danger);
		margin-bottom: 14px;
	}
	.k-actions {
		display: flex;
		justify-content: flex-end;
		gap: 8px;
	}
	.k-btn {
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		color: var(--text);
		font: inherit;
		font-size: var(--fs-lg);
		padding: 7px 14px;
		cursor: pointer;
	}
	.k-btn:hover {
		border-color: var(--border-strong);
	}
	.k-btn.danger {
		border-color: color-mix(in srgb, var(--danger) 55%, transparent);
		color: var(--danger);
	}
	.k-btn:disabled {
		opacity: 0.6;
		cursor: wait;
	}
	.kill-toast {
		position: fixed;
		bottom: 22px;
		left: 50%;
		transform: translateX(-50%);
		background: var(--panel-solid);
		border: 1px solid var(--border-strong);
		border-radius: var(--radius);
		padding: 9px 16px;
		font-size: var(--fs-lg);
		z-index: 101;
	}
	.kill-toast.ok {
		border-color: color-mix(in srgb, var(--ok) 50%, transparent);
		color: var(--ok);
	}
	.kill-toast.deny {
		border-color: color-mix(in srgb, var(--danger) 50%, transparent);
		color: var(--danger);
	}
</style>
