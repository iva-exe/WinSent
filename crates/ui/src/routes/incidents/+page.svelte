<script>
	import { posuvne } from '$lib/posuvne.js';
	// Incidenty (v3, SPEC kap. 16): záseky, pády aplikací a BSOD pod
	// jedním modelem. Seznam + detail s křivkou okna T-5min..T+30s.
	import { onMount } from 'svelte';
	import { rozbal } from '$lib/rozbal.js';
	import { invoke } from '@tauri-apps/api/core';
	import { skryte, skryj, odkryj } from '$lib/hidden.svelte.js';
	import { openMenu, akceKopirovat, akceOtevritUmisteni, oddelovac } from '$lib/itemmenu.svelte.js';
	import {
		TriangleAlert,
		Zap,
		MonitorX,
		Timer,
		RefreshCw,
		Eye,
		FileText,
		EyeOff,
		Download,
		Check,
		ChevronRight
	} from 'lucide-svelte';
	import Sparkline from '$lib/Sparkline.svelte';
	import { barvaBunky, TEXT_JASNY, fmtMem, fmtBps } from '$lib/barvy.js';

	let incidents = $state([]);
	let selected = $state(null);
	let windowPoints = $state([]);
	let loadError = $state('');

	// Druh incidentu → vizuál.
	const kinds = {
		stall: { label: 'Zásek systému', icon: Timer, color: 'var(--warn)' },
		// Pád aplikace je nepříjemnost, BSOD je porucha celého stroje —
		// barvy to musí odlišit, jinak vypadá všechno stejně vážně.
		app_crash: { label: 'Pád aplikace', icon: Zap, color: 'var(--warn)' },
		bsod: { label: 'BSOD / tvrdý pád', icon: MonitorX, color: 'var(--danger)' }
	};
	const kindOf = (k) => kinds[k] ?? { label: k, icon: TriangleAlert, color: 'var(--warn)' };

	// Lidský popis příčiny záseku.
	const causes = {
		paging: 'paging — nedostatek RAM (hard faulty)',
		io: 'saturace disku (fronta / latence)',
		thermal: 'teplotní omezení CPU',
		cpu: 'saturace CPU',
		unknown: 'neznámá příčina (typicky ovladač/DPC)'
	};

	// Hodnota u top procesu záseku. Služba ji ukládá jako holé číslo
	// podle metriky příčiny (svc/incidents.rs, classify_stall): paging =
	// pracovní sada v bajtech, io = čtení + zápis v B/s, jinak CPU %.
	// Dřív se psala bez jednotky — „7340032000" u záseku z pagingu
	// nikomu nic neřeklo.
	function hodnotaTop(cause, v) {
		if (v == null) return '—';
		if (cause === 'paging') return fmtMem(v);
		if (cause === 'io') return fmtBps(v);
		return `${v} %`;
	}
	// Barva jako v tabulce Tasks: procenta CPU podle zátěže, bajty
	// a rychlosti celek nemají (paměť z doby záseku neznáme), ty jen
	// šednou v nule. Výchozí barva seznamu je ale jasná --text, ne
	// ztlumená buňka Tasks — přechod do oranžové proto začíná z ní.
	function barvaTop(cause, text, v) {
		return barvaBunky(text, cause === 'paging' || cause === 'io' ? null : v, TEXT_JASNY);
	}

	function parseDetail(i) {
		try {
			return JSON.parse(i.detail ?? '{}');
		} catch {
			return {};
		}
	}

	function fmtTs(ts) {
		const d = new Date(ts * 1000);
		return d.toLocaleDateString('cs-CZ') + ' ' + d.toLocaleTimeString('cs-CZ');
	}

	// Kontextové menu incidentu.
	//
	// Tady se „Co to je?" ptá na PŘÍČINU, ne na jméno položky: u pádu
	// je to kód výjimky, u BSODu jméno bugchecku, u záseku příčina.
	// Vyhledat „Discord" nikomu nepomůže, vyhledat „0xC0000005
	// ACCESS_VIOLATION" ano.
	function menuIncident(e, row) {
		const i = row.incident;
		const d = i ? parseDetail(i) : {};
		const c = row.report;
		const hex =
			d.exit_hex ??
			(d.exit_code != null
				? '0x' + (d.exit_code >>> 0).toString(16).toUpperCase().padStart(8, '0')
				: null);
		const bug =
			d.bugcheck != null
				? '0x' + d.bugcheck.toString(16).toUpperCase().padStart(8, '0')
				: null;

		// Co se má vyhledat, podle druhu incidentu.
		const hledat = i?.kind === 'bsod'
			? [d.human, bug ? `BSOD ${bug}` : null, 'modrá obrazovka Windows']
			: i?.kind === 'stall'
				? [causes[d.cause] ?? 'zásek systému Windows']
				: [hex ? `${hex} ${d.meaning ? '' : 'exception'}`.trim() : null, c?.module, i?.culprit];

		openMenu(e, {
			title: i ? kindOf(i.kind).label : 'Hlášení Windows',
			subtitle: [i?.culprit ?? c?.app, fmtTs(row.ts)].filter(Boolean).join(' · '),
			hledat: hledat.filter(Boolean),
			items: [
				c?.module
					? {
							label: 'Hledat modul, ve kterém to spadlo',
							icon: 'search',
							hint: c.module,
							run: () =>
								invoke('search_web', { query: `${c.module} crash ${c.app ?? ''}`.trim() })
						}
					: null,
				{
					label: 'Stáhnout záznam incidentu',
					icon: 'file',
					run: () => downloadReport(row)
				},
				oddelovac,
				akceKopirovat(i?.culprit ?? c?.app ?? '', 'Kopírovat viníka'),
				hex ? akceKopirovat(hex, 'Kopírovat kód pádu') : null,
				i && !row.report
					? null
					: {
							label: 'Skrýt z přehledu',
							icon: 'trash',
							disabled: !!i,
							hint: i ? 'vlastní záznam skrýt nejde' : '',
							run: () => hideReport(row)
						}
			]
		});
	}

	async function load() {
		try {
			incidents = await invoke('query_incidents', { limit: 100 });
			loadError = '';
			if (selected && !incidents.some((i) => i.id === selected.id)) selected = null;
		} catch (e) {
			loadError = String(e);
		}
	}

	// Vybraná položka časové osy (ne jen incident — může to být i samotné
	// hlášení Windows, ke kterému žádný náš incident není).
	let selRow = $state(null);

	// Okno metrik: u našeho incidentu ho známe, u hlášení Windows
	// se odvodí od času pádu. Když v tu dobu hlídač neběžel, prostě
	// nic nepřijde a UI to řekne — nedomýšlí se. Jedno místo pro výběr
	// i export, ať se meze nerozejdou.
	function oknoRadku(row) {
		return {
			from: row.incident?.window_from ?? row.ts - 300,
			to: row.incident?.window_to ?? row.ts + 30
		};
	}

	async function selectRow(row) {
		selRow = row;
		selected = row.incident;
		windowPoints = [];
		const { from, to } = oknoRadku(row);
		try {
			windowPoints = await invoke('query_system_history', { from, to });
		} catch {
			windowPoints = [];
		}
	}

	// Křivka systému v okně incidentu (CPU %) — z retenční kaskády,
	// takže funguje i pro starší incidenty (řidší body).
	async function select(i) {
		selected = i;
		windowPoints = [];
		const from = i.window_from ?? i.ts - 300;
		const to = i.window_to ?? i.ts + 30;
		try {
			windowPoints = await invoke('query_system_history', { from, to });
		} catch {
			windowPoints = [];
		}
	}

	// Jeden seznam ze dvou zdrojů.
	//
	// Naše incidenty (co hlídač viděl na vlastní oči) a hlášení, která
	// si uložily Windows, jsou dva pohledy na tutéž věc. Náš pád
	// aplikace a hlášení Windows o témže pádu je JEDNA událost —
	// spáruje se podle času a jména, ať uživatel nevidí dva řádky
	// o jednom pádu. V detailu je pak vidět, ze kterých zdrojů to je.
	//
	// Co se nespáruje, zůstane samostatně: Windows zaznamenají pád
	// i tehdy, když hlídač neběžel, a hlídač vidí záseky, o kterých
	// Windows nevědí.
	const PAIR_WINDOW_S = 120;

	let allRows = $derived.by(() => {
		const used = new Set();
		const rows = incidents.map((i) => {
			const d = parseDetail(i);
			// Jméno, pod kterým bychom pád našli v hlášení Windows.
			const name = (i.culprit ?? d.name ?? '').toLowerCase();
			let report = null;
			if (i.kind === 'app_crash' && name) {
				for (let k = 0; k < crashes.length; k++) {
					if (used.has(k)) continue;
					const c = crashes[k];
					if (
						Math.abs(c.ts - i.ts) <= PAIR_WINDOW_S &&
						(c.app.toLowerCase() === name || name.includes(c.app.toLowerCase()))
					) {
						report = c;
						used.add(k);
						break;
					}
				}
			}
			return { key: `i${i.id}`, ts: i.ts, incident: i, report };
		});
		// Klíč hlášení Windows se skládá z obsahu, ne z pořadí v poli —
		// pořadí se mezi spuštěními mění a skrytá položka by se pak
		// vrátila, případně by zmizela jiná.
		//
		// Ts má celé sekundy, takže dva pády téže aplikace ve stejné
		// sekundě (víc procesů po resetu ovladače grafiky, smyčka
		// pád–restart) daly stejný klíč a duplicitní klíč v {#each}
		// shodil celou sekci (Svelte to hlídá i v release buildu).
		// Druhý a další dostanou pořadové #n; první zůstává ve starém
		// tvaru, ať se nevrátí, co si uživatel už dřív skryl. Pořadí
		// mezi stejnými (app, ts) dává protokol (od nejnovějšího podle
		// EventRecordID), takže #n mezi spuštěními sedí.
		const videno = new Map();
		crashes.forEach((c, k) => {
			if (used.has(k)) return;
			const zaklad = `c:${c.app}:${c.ts}`;
			const n = videno.get(zaklad) ?? 0;
			videno.set(zaklad, n + 1);
			rows.push({ key: n === 0 ? zaklad : `${zaklad}#${n}`, ts: c.ts, incident: null, report: c });
		});
		return rows.sort((a, b) => b.ts - a.ts);
	});

	let timeline = $derived(allRows.filter((r) => !hidden.has(r.key)));
	let hiddenRows = $derived(allRows.filter((r) => hidden.has(r.key)));

	// Index bodu nejblíž okamžiku incidentu (marker ve sparkline).
	let markerIdx = $derived.by(() => {
		if (!selRow || windowPoints.length === 0) return null;
		let best = 0;
		for (let k = 1; k < windowPoints.length; k++) {
			if (Math.abs(windowPoints[k].ts - selRow.ts) < Math.abs(windowPoints[best].ts - selRow.ts))
				best = k;
		}
		return best;
	});

	// Skrytí řádku, který pochází JEN z protokolu Windows.
	//
	// Smazat se nedá — je to jejich záznam, ne náš, a sahat do protokolu
	// událostí by bylo přesně to, co tenhle nástroj nedělá. Schová se
	// tedy jen z našeho seznamu a pamatuje se to mezi spuštěními.
	// Klíč i celá logika skrývání bydlí v $lib/hidden.svelte.js.
	// Skryté drží sdílený modul, ne tahle stránka: závisí na nich
	// i odznak v navigaci a ten má zhasnout hned při kliknutí.
	let hidden = $derived(skryte.klice);

	function hideReport(row, ev) {
		ev?.stopPropagation();
		skryj(row.key);
		if (selRow?.key === row.key) {
			selRow = null;
			selected = null;
		}
	}

	// Vrácení skryté položky zpět mezi ostatní.
	function unhideReport(row, ev) {
		ev?.stopPropagation();
		odkryj(row.key);
	}

	// Sekce skrytých je po startu zavřená — je to archiv, ne seznam.
	let showHidden = $state(false);
	// Když je archiv jediné, co na stránce je, otevře se sám — jinak by
	// uživatel koukal na jediný zavřený řádek. Jednorázově, ať se dá
	// pořád zavřít.
	let archivOtevrenSam = false;
	$effect(() => {
		if (!archivOtevrenSam && timeline.length === 0 && hiddenRows.length > 0) {
			archivOtevrenSam = true;
			showHidden = true;
		}
	});

	// Hlášení o pádech, která mají uložená Windows.
	//
	// Nezávislé na našich incidentech: Windows zaznamenávají pád i tehdy,
	// když jsme zrovna neběželi, a vědí u něj to podstatné — ve kterém
	// modulu to spadlo. Bez toho je „aplikace spadla" k ničemu.
	let crashes = $state([]);

	async function loadCrashes() {
		try {
			crashes = await invoke('query_crash_reports', { limit: 40 });
		} catch {
			crashes = [];
		}
	}

	// Podklady, které se dotahují až při exportu.
	//
	// Do souboru má jít všechno, na co umíme přijít — tabulka procesů
	// v okamžiku pádu, hodnoty jednotlivých jader, disků a GPU, soupis
	// hardwaru i ovladačů. V UI by to byla zeď, v souboru pro odborníka
	// nebo model je to přesně to, oč jde. Načítá se proto až na kliknutí,
	// ne dopředu.
	async function gatherExtras(row) {
		const out = { procs: [], detail: null, hw: null, drivers: null, sys: null, points: [] };
		// Okno metrik se načítá pro EXPORTOVANÝ řádek. Dřív se bralo
		// z windowPoints, tedy z řádku, který je zrovna vybraný — export
		// z kontextového menu jiného řádku pak nesl CPU/RAM/síť cizího
		// incidentu, a bez výběru tvrdil, že hlídač tehdy neběžel.
		try {
			const { from, to } = oknoRadku(row);
			out.points = await invoke('query_system_history', { from, to });
		} catch {
			/* z té doby nejsou vzorky — soubor to řekne */
		}
		try {
			const r = await invoke('query_procs_at', { ts: row.ts });
			out.procs = r?.rows ?? [];
			out.procsTs = r?.ts;
		} catch {
			/* v historii už nic není */
		}
		try {
			out.detail = await invoke('query_detail_at', { ts: row.ts });
		} catch {
			/* jádra/disky/GPU z té doby nemáme */
		}
		try {
			out.hw = await invoke('query_hardware');
		} catch {
			/* hardware je aktuální stav, ne stav v čase pádu */
		}
		try {
			out.drivers = await invoke('query_drivers');
		} catch {
			/* bez ovladačů to bude jen kratší */
		}
		try {
			out.sys = await invoke("query_sys_info");
		} catch {
			/* nevadí */
		}
		// Výpisy paměti čte služba — do C:\Windows\Minidump a do cizích
		// profilů běžný uživatel nevidí.
		try {
			const d = row.incident ? parseDetail(row.incident) : {};
			out.dumps = await invoke("query_incident_dumps", {
				app: row.report?.app ?? row.incident?.culprit ?? "",
				ts: row.ts,
				dumpPath: d.dump ?? ""
			});
		} catch (e) {
			out.dumps = `Výpisy se nepodařilo přečíst: `;
		}
		return out;
	}

	// Export incidentu do textového souboru.
	//
	// Účel je konkrétní: poslat to někomu, kdo tomu rozumí — člověku
	// nebo modelu. Proto se do souboru dává VŠECHNO, co k incidentu
	// máme, i to, co je v UI schované, a v podobě, která se dá přečíst
	// bez téhle aplikace. Žádné odesílání nikam: soubor se uloží
	// a co s ním bude dál, rozhoduje uživatel.
	function reportText(row, x) {
		const i = row.incident;
		const rep = row.report;
		const d = i ? parseDetail(i) : {};
		const L = [];
		L.push('WINSENT — ZÁZNAM O INCIDENTU');
		L.push('='.repeat(60));
		L.push(`Kdy:      ${fmtTs(row.ts)}  (unix ${row.ts})`);
		L.push(`Druh:     ${i ? kindOf(i.kind).label : 'Pád aplikace'}`);
		L.push(
			`Zdroje:   ${[i ? 'hlídač Winsent' : null, rep ? 'protokol Windows' : null]
				.filter(Boolean)
				.join(' + ')}`
		);
		L.push('');

		if (rep) {
			L.push('CO O TOM PÍŠOU WINDOWS');
			L.push('-'.repeat(60));
			L.push(rep.summary);
			L.push('');
			L.push(rep.detail);
			if (rep.repeats > 1) L.push(`Opakování: ${rep.repeats}x ve stejném místě`);
			L.push('');
		}

		if (i) {
			L.push('CO VIDĚL HLÍDAČ');
			L.push('-'.repeat(60));
			L.push(`Viník:      ${i.culprit ?? 'nezjištěn'}`);
			if (i.identity_key) L.push(`Identita:   ${i.identity_key}`);
			if (i.kind === 'stall') {
				L.push(`Výpadek:    ${d.lag_ms ?? '—'} ms`);
				L.push(`Příčina:    ${causes[d.cause] ?? d.cause ?? '—'}`);
			}
			if (i.kind === 'app_crash' && d.exit_code != null) {
				L.push(
					`Exit kód:   0x${d.exit_code.toString(16).toUpperCase().padStart(8, '0')} (${d.exit_code})`
				);
				if (d.meaning) L.push(`Význam:     ${d.meaning}`);
				L.push(`Proces:     ${d.name || '—'}`);
			}
			if (i.kind === 'bsod') {
				L.push(
					`Bugcheck:   ${d.bugcheck != null ? '0x' + d.bugcheck.toString(16).toUpperCase().padStart(8, '0') : '—'}`
				);
				if (d.human) L.push(`Význam:     ${d.human}`);
				if (d.params) L.push(`Parametry:  ${JSON.stringify(d.params)}`);
				if (d.dump) L.push(`Minidump:   ${d.dump}`);
			}
			if (i.etl_path) L.push(`Černá skříňka: ${i.etl_path}`);
			L.push(`Okno:       ${fmtTs(i.window_from ?? row.ts - 300)} .. ${fmtTs(i.window_to ?? row.ts + 30)}`);
			if (d.top?.length) {
				L.push('');
				L.push('Nejnáročnější procesy v okně:');
				for (const t of d.top) L.push(`  ${String(t.pid).padStart(6)}  ${t.name || '(bez jména)'}  ${hodnotaTop(d.cause, t.value)}`);
			}
			L.push('');
			L.push('Surový detail (JSON):');
			L.push(i.detail ?? '{}');
			L.push('');
		}

		L.push('CO DĚLAL POČÍTAČ V TU CHVÍLI');
		L.push('-'.repeat(60));
		const pts = x?.points ?? [];
		if (pts.length > 1) {
			// GPU% jako v záznamu o počítači; pomlčka = stroj GPU nehlásil.
			L.push('čas                     CPU%   RAM MB  GPU%   síť dolů B/s   síť nahoru B/s');
			for (const p of pts) {
				L.push(
					[
						fmtTs(p.ts).padEnd(22),
						String(Math.round(p.cpu_pct)).padStart(5),
						String(p.mem_used_mb).padStart(8),
						String(p.gpu_pct == null ? '—' : Math.round(p.gpu_pct)).padStart(5),
						String(p.net_rx_bps).padStart(14),
						String(p.net_tx_bps).padStart(15)
					].join(' ')
				);
			}
		} else {
			L.push('Z té doby nejsou naměřená data — hlídač tehdy neběžel,');
			L.push('nebo jsou vzorky za hranicí retence.');
		}
		if (rep?.raw) {
			L.push('');
			L.push('SYROVÝ ZÁZNAM Z PROTOKOLU WINDOWS');
			L.push('-'.repeat(60));
			L.push(rep.raw);
			L.push('');
		}

		if (x?.detail) {
			L.push('');
			L.push('KOMPONENTY V OKAMŽIKU INCIDENTU');
			L.push('-'.repeat(60));
			L.push(`(nejbližší uložený vzorek: ${fmtTs(x.detail.ts)})`);
			if (x.detail.cores?.length) {
				L.push('');
				L.push('Zátěž jader:');
				x.detail.cores.forEach((c, k) => L.push(`  jádro ${String(k).padStart(3)}  ${c.toFixed(1)} %`));
			}
			if (x.detail.disks?.length) {
				L.push('');
				L.push('Disky (B/s):');
				L.push('  disk        čtení          zápis');
				for (const d of x.detail.disks) {
					L.push(
						`  ${String(d.index).padStart(4)}  ${String(d.r_bps).padStart(12)}  ${String(d.w_bps).padStart(13)}`
					);
				}
			}
			// Teplota CPU v okamžiku incidentu (jen když ji tehdy dával PawnIO).
			// Blok stejného tvaru jako GPU, ať čtenář najde obě teploty
			// pod stejným popiskem. Zaokrouhleno: starší vzorky jsou průměry
			// z kaskády a psaly by „45.333332 °C".
			if (x.detail.cpu_temp_c != null) {
				L.push('');
				L.push('CPU:');
				L.push(`  teplota:     ${Math.round(x.detail.cpu_temp_c)} °C`);
			}
			if (x.detail.gpu) {
				const g = x.detail.gpu;
				L.push('');
				L.push('GPU:');
				L.push(`  teplota:     ${g.temp_c != null ? Math.round(g.temp_c) : '—'} °C`);
				L.push(`  VRAM:        ${g.vram_used_mb ?? '—'} / ${g.vram_total_mb ?? '—'} MB`);
				L.push(`  spotřeba:    ${g.power_w != null ? g.power_w.toFixed(1) : '—'} W`);
				L.push(`  takt:        ${g.clock_mhz ?? '—'} MHz`);
			}
		}

		if (x?.procs?.length) {
			L.push('');
			L.push('VŠECHNY PROCESY V OKAMŽIKU INCIDENTU');
			L.push('-'.repeat(60));
			L.push(`(vzorek z ${fmtTs(x.procsTs ?? row.ts)}, ${x.procs.length} procesů)`);
			// GPU% jako v Tasks při zámku času; VRAM historie neukládá.
			L.push('   PID  název                          CPU%   GPU%      RAM MB   čtení B/s  zápis B/s');
			for (const p of x.procs) {
				L.push(
					[
						String(p.pid).padStart(6),
						'  ',
						(p.name ?? '').padEnd(30).slice(0, 30),
						String((p.cpu_pct ?? 0).toFixed(1)).padStart(5),
						(p.gpu_pct == null ? '—' : p.gpu_pct.toFixed(1)).padStart(7),
						String(Math.round((p.ws_bytes ?? 0) / 1048576)).padStart(12),
						String(p.disk_r_bps ?? 0).padStart(12),
						String(p.disk_w_bps ?? 0).padStart(11)
					].join('')
				);
			}
		}

		if (x?.sys) {
			L.push('');
			L.push('SESTAVA POČÍTAČE');
			L.push('-'.repeat(60));
			const s = x.sys;
			L.push(`CPU:  ${s.cpu_name ?? '—'}  (${s.physical_cores ?? '?'} jader / ${s.logical_cores ?? '?'} vláken, ${s.cpu_base_mhz ?? '?'} MHz)`);
			L.push(`GPU:  ${s.gpu_name ?? '—'}`);
			for (const m of s.ram_modules ?? []) {
				// Na čem modul běží, ne co umí — u incidentu je důležitý
				// skutečný stav. Takt se píše zvlášť, ať se „1600" z jiného
				// nástroje nedá splést s polovičním výkonem.
				const typ = m.mem_type ? ` ${m.mem_type}` : '';
				const takt = m.clock_mhz ? ` (takt ${m.clock_mhz} MHz)` : '';
				const vel = m.size_mb ? `${m.size_mb} MB` : 'velikost neznámá';
				L.push(`RAM:  ${vel}${typ} @ ${m.configured_mts || m.speed_mts || '?'} MT/s${takt}  slot ${m.slot ?? '?'}  ${m.manufacturer ?? ''} ${m.part_number ?? ''}`);
			}
			for (const d of s.disks ?? []) L.push(`Disk: [${d.index}] ${d.model}`);
		}

		if (x?.hw) {
			const h = x.hw;
			L.push('');
			L.push('HARDWARE — AKTUÁLNÍ STAV');
			L.push('-'.repeat(60));
			L.push('(soupis je z doby exportu, ne z okamžiku incidentu)');
			if (h.board) {
				L.push(`Deska: ${h.board.manufacturer ?? ''} ${h.board.product ?? ''}  BIOS ${h.board.bios_version ?? '?'} z ${h.board.bios_date ?? '?'}`);
			}
			if (h.cpu_thermal) {
				// `throttling` je jen „takt teď pod 95 % maxima" bez ohledu
				// na zátěž — v klidu běžné úsporné řízení. Dřív tu stálo
				// „omezení: ano" a čtenář exportu (člověk i AI) z toho četl
				// přehřívání. O brzdění rozhoduje příznak u incidentu, ne tohle.
				const podMax = h.cpu_thermal.throttling
					? ' — takt je teď pod maximem (v klidu běžné úsporné řízení, o přehřívání to nic neříká)'
					: '';
				// Teplota jen když ji někdo hlásí, zaokrouhlená — stejně jako
				// v záznamu o počítači (pcreport.js). „— °C" nebyl údaj, jen šum.
				const c = h.cpu_thermal;
				const teplota =
					c.celsius != null ? `teplota ${Math.round(c.celsius)} °C (zdroj: ${c.temp_source}), ` : '';
				L.push(`CPU: ${teplota}takt ${c.clock_mhz ?? '?'}/${c.max_mhz ?? '?'} MHz${podMax}`);
			}
			for (const d of h.disks ?? []) {
				L.push(
					`Disk [${d.index}] ${d.model}: teplota ${d.temp_c ?? '—'} °C, opotřebení ${d.used_pct ?? '—'} %, rezerva ${d.spare_pct ?? '—'} %, kritických ${d.critical ?? '—'}`
				);
			}
			for (const v of h.volumes ?? []) {
				L.push(
					`Svazek ${v.letter}: ${v.label || '(bez názvu)'} ${v.fs}  volno ${Math.round(v.free_bytes / 1e9)} / ${Math.round(v.total_bytes / 1e9)} GB`
				);
			}
			if (h.battery) {
				L.push(`Baterie: ${h.battery.percent ?? '—'} %, opotřebení ${h.battery.wear_pct ?? '—'} %`);
			}
			L.push('');
			L.push(`Zařízení (${(h.devices ?? []).length}):`);
			for (const d of h.devices ?? []) {
				L.push(
					`  ${(d.group_name || d.name || '').padEnd(42).slice(0, 42)} ${(d.manufacturer ?? '').padEnd(24).slice(0, 24)} ${d.driver_version ?? ''} ${d.driver_date ?? ''}${d.problem_code ? `  PROBLÉM ${d.problem_code}` : ''}`
				);
				L.push(`      ${d.class} · ${d.hardware_id}`);
			}
		}

		if (x?.drivers?.drivers?.length) {
			L.push('');
			L.push(`OVLADAČE (${x.drivers.drivers.length})`);
			L.push('-'.repeat(60));
			for (const d of x.drivers.drivers) {
				L.push(
					`  ${(d.device ?? '').padEnd(40).slice(0, 40)} ${(d.provider ?? '').padEnd(26).slice(0, 26)} ${(d.version ?? '').padEnd(18)} ${d.date ?? ''}${d.third_party ? '  [od výrobce]' : ''}${d.problem_code ? `  PROBLÉM ${d.problem_code}` : ''}`
				);
			}
		}

		// Výpisy paměti až úplně nakonec — je to nejobjemnější část
		// a čtenář (člověk i model) chce nejdřív příběh, pak důkazy.
		if (x?.dumps) {
			L.push('');
			L.push('='.repeat(60));
			L.push('VÝPISY PAMĚTI A HLÁŠENÍ WINDOWS (surová data)');
			L.push('='.repeat(60));
			L.push('U výpisu padlé aplikace je klíčový řádek VINÍK: adresa výjimky');
			L.push('porovnaná se seznamem načtených modulů. Jména funkcí bez ladicích');
			L.push('symbolů určit nejde — na to je potřeba debugger a symboly Microsoftu.');
			L.push(x.dumps);
		}

		L.push('');
		L.push('-'.repeat(60));
		L.push('Vygeneroval Winsent. Údaje pocházejí z tohoto počítače;');
		L.push('nic se nikam neodesílá — co se souborem bude dál, je na tobě.');
		return L.join('\n');
	}

	// Stav tlačítka: sbírám → uloženo. Bez odezvy uživatel neví, jestli
	// se kliknutí vůbec chytlo — a sběr podkladů chvíli trvá.
	let exportState = $state('idle');
	let exportName = $state('');
	let exportPath = $state('');

	async function downloadReport(row) {
		if (exportState === 'busy') return;
		exportState = 'busy';
		try {
			const extras = await gatherExtras(row);
			const stamp = new Date(row.ts * 1000)
				.toISOString()
				.slice(0, 19)
				.replace(/[:T]/g, '-');
			const name = `winsent-incident-${stamp}.txt`;
			// Ukládá se přes službu, ne stažením přes prohlížeč: jen tak
			// víme, kam soubor spadl, a můžeme rovnou otevřít složku.
			exportPath = await invoke('save_report', {
				name,
				text: reportText(row, extras)
			});
			exportName = name;
			exportState = 'done';
			// Otevřít složku a soubor v ní rovnou označit — uživatel ho
			// nemusí hledat.
			try {
				await invoke('open_path', { path: exportPath });
			} catch {
				/* Průzkumník se neotevřel; cesta je pořád vidět v tlačítku */
			}
			setTimeout(() => {
				if (exportState === 'done') exportState = 'idle';
			}, 8000);
		} catch (e) {
			exportName = String(e);
			exportState = 'error';
			setTimeout(() => {
				if (exportState === 'error') exportState = 'idle';
			}, 8000);
		}
	}

	// Deep-link z grafu v Tasks: ?id=<incident> → vybrat ten řádek
	// a doskrolovat k němu. Data chodí asynchronně, takže se to zkouší,
	// dokud řádek nepřibude (nebo se to po chvíli vzdá).
	function openIncident(id, tries = 0) {
		const row = allRows.find((r) => r.incident?.id === id);
		if (row) {
			// Skrytý incident by po deep-linku zůstal neviditelný —
			// otevřeme rovnou i archiv, ať je vidět, kam nás to poslalo.
			if (hidden.has(row.key)) showHidden = true;
			selectRow(row);
			requestAnimationFrame(() => {
				document
					.querySelector('.list .row.active')
					?.scrollIntoView({ block: 'center', behavior: 'smooth' });
			});
		} else if (tries < 20) {
			setTimeout(() => openIncident(id, tries + 1), 250);
		}
	}

	// Celková RAM pro graf v detailu. Body historie celek nenesou, takže
	// jednou živý snímek, jako to dělá Tasks; mezi incidenty se nemění.
	let memTotalMb = $state(null);
	async function loadMemTotal() {
		try {
			memTotalMb = (await invoke('query_system'))?.mem_total_mb || null;
		} catch {
			/* bez celku se škáluje k maximu okna jako dřív */
		}
	}

	onMount(() => {
		load();
		loadCrashes();
		loadMemTotal();
		const want = Number(new URLSearchParams(window.location.search).get('id'));
		if (Number.isFinite(want) && want > 0) {
			history.replaceState(null, '', '/incidents');
			openIncident(want);
		}
		const t = setInterval(load, 15000);
		return () => clearInterval(t);
	});
</script>

<div class="page">
	<header class="head">
		<h1>Incidenty</h1>
		<span class="sub">záseky · pády aplikací · BSOD — s nahranou časovou osou</span>
		<button class="refresh" onclick={load} title="Obnovit"><RefreshCw size={15} /></button>
	</header>

	{#if loadError}
		<p class="empty">Nelze načíst incidenty: {loadError}</p>
	<!-- Podmínka je na VŠECHNY řádky, ne na viditelné. Když se skryly
	     všechny, celý seznam i s kategorií skrytých zmizel a nebylo se
	     k nim jak vrátit — skrytí není smazání a nesmí se tak chovat. -->
	{:else if allRows.length === 0}
		<div class="empty explain">
			<p><b>Zatím žádné incidenty — to je dobře.</b></p>
			<p>
				Winsent na pozadí nepřetržitě nahrává stav systému. Když se něco pokazí, objeví se
				to tady i s kontextem, který jinde nenajdeš:
			</p>
			<p>
				<Timer size={14} /> <b>Zásek systému</b> — celé PC přestane reagovat; hlídač to změří
				a určí viníka (disk / RAM / CPU / přehřátí).<br />
				<Zap size={14} /> <b>Pád aplikace</b> — proces skončil chybou; uvidíš exit kód
				a co se dělo 5 minut předtím.<br />
				<MonitorX size={14} /> <b>Modrá obrazovka</b> — po restartu se přečte minidump
				a bugcheck se přeloží do lidské řeči.
			</p>
		</div>

	{:else}
		<div class="cols">
			<ul class="list" use:posuvne={{ vyber: '.row.active', druh: 'radek' }}>
				{#each timeline as row (row.key)}
					{@const i = row.incident}
					{@const k = i ? kindOf(i.kind) : kinds.app_crash}
					<li>
						<button class="row" class:active={selRow?.key === row.key} onclick={() => selectRow(row)} oncontextmenu={(e) => menuIncident(e, row)}>
							<span class="kind-ico" style:color={k.color}><k.icon size={16} /></span>
							<span class="row-main">
								<span class="row-title">
									{k.label}
									<!-- Odkud to víme. Řádek bez našeho incidentu je
									     pád, který zaznamenaly jen Windows — typicky
									     proto, že hlídač tehdy neběžel. -->
									{#if !i}
										<span class="src">jen ze záznamu Windows</span>
									{:else if row.report}
										<span class="src both">hlídač + Windows</span>
									{/if}
								</span>
								<span class="row-culprit">
									{row.report?.app ?? i?.culprit ?? '—'}
								</span>
							</span>
							<span class="row-ts">{fmtTs(row.ts)}</span>
							<!-- Jediná akce je skrýt. Mazat záznam pádu nedává
							     smysl: hlášení Windows není naše a náš vlastní
							     incident je doklad o tom, co se stalo. Skryté
							     položky zůstanou dole v seznamu. -->
							<span
								class="row-del"
								role="button"
								tabindex="-1"
								title="Skrýt ze seznamu (nic se nemaže — najdeš ho dole ve Skrytých)"
								onclick={(ev) => hideReport(row, ev)}
								onkeydown={() => {}}><EyeOff size={15} /></span
							>
						</button>
					</li>
				{/each}

					{#if timeline.length === 0}
						<li class="list-empty">
							<p><b>Všechno je skryté.</b></p>
							<p>Nic se nesmazalo — níž ve „Skrytých položkách" je ikonou oka vrátíš zpět.</p>
						</li>
					{/if}

					<!-- Skryté položky nejdou pryč, jen dolů a došeda. Kdo si
					     řádek schoval omylem, musí ho mít kde najít; a seznam,
					     ze kterého se dá nenávratně mizet, by lhal o tom, co
					     se v počítači stalo. -->
					{#if hiddenRows.length}
						<li class="hid-head">
							<button class="hid-toggle" class:on={showHidden} onclick={() => (showHidden = !showHidden)}>
								<ChevronRight class="hid-caret" size={15} strokeWidth={2.25} />
								<EyeOff size={15} />
								<span>Skryté položky</span>
								<span class="hid-n">{hiddenRows.length}</span>
							</button>
						</li>
						{#if showHidden}
							<li transition:rozbal><ul class="hid-ul">
							{#each hiddenRows as row (row.key)}
								{@const hk = row.incident ? kindOf(row.incident.kind) : kinds.app_crash}
								<li>
									<button
										class="row hid"
										class:active={selRow?.key === row.key}
										onclick={() => selectRow(row)}
									>
										<span class="kind-ico"><hk.icon size={16} /></span>
										<span class="row-main">
											<span class="row-title">{hk.label}</span>
											<span class="row-culprit">
												{row.report?.app ?? row.incident?.culprit ?? '—'}
											</span>
										</span>
										<span class="row-ts">{fmtTs(row.ts)}</span>
										<span
											class="row-del"
											role="button"
											tabindex="-1"
											title="Vrátit zpět do seznamu"
											onclick={(ev) => unhideReport(row, ev)}
											onkeydown={() => {}}><Eye size={15} /></span
										>
									</button>
								</li>
							{/each}
							</ul></li>
						{/if}
					{/if}
			</ul>

			<section class="detail">
				{#if !selRow}
					<p class="empty">Vyber položku vlevo.</p>
				{:else}
					{@const selected = selRow.incident}
					{@const rep = selRow.report}
					{@const k = selected ? kindOf(selected.kind) : kinds.app_crash}
					{@const d = selected ? parseDetail(selected) : {}}
					<div class="d-head">
						<span class="kind-ico big" style:color={k.color}><k.icon size={21} /></span>
						<div>
							<h2>{k.label}</h2>
							<span class="d-ts">{fmtTs(selRow.ts)}</span>
						</div>
					</div>

					<!-- Co o tom píšou Windows. Nahoře, protože tohle je ta
					     věta, kvůli které sem člověk přišel. -->
					{#if rep}
						<p class="story">{rep.summary}</p>
						<pre class="story-detail">{rep.detail}</pre>
						{#if rep.repeats > 1}
							<p class="story-rep">Totéž se stalo {rep.repeats}× ve stejném místě.</p>
						{/if}
					{/if}

					{#if selected}
					<div class="d-grid">
						<div class="d-item wide">
							<span class="d-label">Viník</span>
							<span class="d-value">{selected.culprit ?? "nezjištěn"}</span>
						</div>
						{#if selected.kind === 'stall'}
							<div class="d-item">
								<span class="d-label">Výpadek</span>
								<span class="d-value mono">{d.lag_ms ?? '—'} ms</span>
							</div>
							<div class="d-item wide">
								<span class="d-label">Příčina</span>
								<span class="d-value">{causes[d.cause] ?? d.cause ?? '—'}</span>
							</div>
						{/if}
						{#if selected.kind === 'app_crash'}
							<div class="d-item">
								<span class="d-label">Exit kód</span>
								<span class="d-value mono"
									>0x{(d.exit_code ?? 0).toString(16).toUpperCase().padStart(8, '0')}</span
								>
							</div>
							<div class="d-item">
								<span class="d-label">Proces</span>
								<span class="d-value mono">{d.name || '—'}</span>
							</div>
							<!-- Holý exit kód nic neříká ani člověku, který ví,
							     kam se dívat. Význam chodí ze služby jen u kódů,
							     které opravdu známe — nic se nedomýšlí. -->
							{#if d.meaning}
								<div class="d-item wide">
									<span class="d-label">Význam</span>
									<span class="d-value">{d.meaning}</span>
								</div>
							{/if}
						{/if}
						{#if selected.kind === 'bsod'}
							<div class="d-item">
								<span class="d-label">Bugcheck</span>
								<span class="d-value mono"
									>{d.bugcheck != null
										? '0x' + d.bugcheck.toString(16).toUpperCase().padStart(8, '0')
										: '—'}</span
								>
							</div>
							{#if d.dump}
								<div class="d-item wide">
									<span class="d-label">Minidump</span>
									<span class="d-value mono small">{d.dump}</span>
								</div>
							{/if}
						{/if}
						{#if selected.etl_path}
							<div class="d-item wide">
								<span class="d-label">Černá skříňka</span>
								<span class="d-value mono small">{selected.etl_path}</span>
							</div>
						{/if}
					</div>

					{#if d.top?.length}
						<h3 class="sec">Top procesy v okně</h3>
						<ul class="top">
							{#each d.top as t (t.pid)}
								{@const text = hodnotaTop(d.cause, t.value)}
								<li>
									<span class="mono dim">{t.pid}</span>
									<span>{t.name || '(bez jména)'}</span>
									<span class="mono" style:color={barvaTop(d.cause, text, t.value)}>{text}</span>
								</li>
							{/each}
						</ul>
					{/if}
					{/if}

					<h3 class="sec">Co dělal počítač v tu chvíli</h3>
					{#if windowPoints.length > 1}
						<!-- RAM v procentech z celé paměti, jako graf RAM v Tasks.
						     Maximum okna je jen záloha, když celek nepřišel: s ním
						     vrchol okna vždycky došel na 100 % a zčervenal, i když
						     byla paměť obsazená z pětiny. -->
						{@const memCelek = memTotalMb || Math.max(...windowPoints.map((p) => p.mem_used_mb), 1)}
						{@const maxNet = Math.max(
							...windowPoints.map((p) => p.net_rx_bps + p.net_tx_bps),
							1
						)}
						<div class="spark">
							<span class="spark-l">CPU</span>
							<Sparkline
								values={windowPoints.map((p) => p.cpu_pct)}
								height={48}
								marker={markerIdx}
							/>
						</div>
						<div class="spark">
							<span class="spark-l">RAM</span>
							<Sparkline
								values={windowPoints.map((p) => (p.mem_used_mb / memCelek) * 100)}
								height={48}
								marker={markerIdx}
							/>
						</div>
						<div class="spark">
							<span class="spark-l">Síť</span>
							<!-- Síť zátěž není (nemá strop), škáluje se k maximu okna —
							     proto jednou barvou stahování, ne gradientem, který by
							     vrchol okna vždycky namaloval červeně. -->
							<Sparkline
								values={windowPoints.map(
									(p) => ((p.net_rx_bps + p.net_tx_bps) / maxNet) * 100
								)}
								height={48}
								marker={markerIdx}
								barva="var(--net-down)"
							/>
						</div>
						<div class="spark-range">
							<span>{fmtTs(windowPoints[0].ts)}</span>
							<span>linka = okamžik incidentu</span>
							<span>{fmtTs(windowPoints[windowPoints.length - 1].ts)}</span>
						</div>
					{:else}
						<!-- Poctivě: metriky máme jen po dobu retence a hlášení
						     Windows bývají starší. Nedomýšlí se nic. -->
						<p class="empty small">
							Z té doby už nemáme naměřená data — hlídač tehdy neběžel,
							nebo jsou vzorky za hranicí retence.
						</p>
					{/if}
					<!-- Celý incident do textového souboru. Účel je poslat to
					     někomu, kdo tomu rozumí — člověku nebo modelu. Proto
					     tam jde všechno, i to, co je v UI schované. -->
					<button
						class="export"
						class:done={exportState === 'done'}
						class:err={exportState === 'error'}
						disabled={exportState === 'busy'}
						onclick={() => downloadReport(selRow)}
					>
						{#if exportState === 'busy'}
							<RefreshCw size={15} class="spin" />
							Sbírám podklady…
						{:else if exportState === 'done'}
							<Check size={15} />
							Uloženo — otevírám složku
						{:else if exportState === 'error'}
							<TriangleAlert size={15} />
							Nepovedlo se: {exportName}
						{:else}
							<Download size={15} />
							Stáhnout záznam
						{/if}
					</button>
					<p class="foot">
						Ikonou oka v seznamu položku schováš — nic se nemaže, najdeš ji dole
						ve Skrytých položkách a odtud ji vrátíš zpět.
					</p>
				{/if}
			</section>
		</div>
	{/if}
	<p class="page-note">
		Seznam spojuje dva zdroje: co viděl hlídač na vlastní oči a co si o pádu uložily samy
		Windows. Pád, který zachytily oba, je jeden řádek — u ostatních je napsáno, odkud
		informace je. Modul, ve kterém pád nastal, říká, KDE se to stalo, ne proč; když je to
		systémová knihovna, obvykle to neznamená chybu Windows.
	</p>
</div>

<style>
	/* Export — akce, ne dekorace, takže výrazněji než poznámka pod ní. */
	.export {
		display: inline-flex;
		align-items: center;
		gap: 7px;
		margin-top: 16px;
		padding: 7px 13px;
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		background: var(--surface);
		color: var(--text-dim);
		font: inherit;
		font-size: var(--fs-md);
		cursor: pointer;
	}
	.export:disabled {
		opacity: 0.75;
		cursor: default;
	}
	/* Potvrzení, že se soubor opravdu uložil — a jak se jmenuje. */
	.export.done {
		color: var(--ok);
		border-color: color-mix(in srgb, var(--ok) 55%, transparent);
		background: color-mix(in srgb, var(--ok) 10%, transparent);
	}
	.export.err {
		color: var(--danger);
		border-color: color-mix(in srgb, var(--danger) 55%, transparent);
	}
	:global(.export .spin) {
		animation: spin 1s linear infinite;
	}
	@keyframes spin {
		to {
			transform: rotate(360deg);
		}
	}
	.export:hover {
		color: var(--text);
		background: var(--surface-hover);
		box-shadow: inset 0 0 0 1px var(--border-strong);
	}
	/* Odkud informace je — drobné, ať nepřebije název incidentu. */
	.src {
		font-family: var(--font-mono);
		font-size: var(--fs-3xs);
		letter-spacing: 0.02em;
		padding: 1px 6px;
		border-radius: 999px;
		border: 1px solid var(--border);
		color: var(--text-faint);
		vertical-align: middle;
	}
	.src.both {
		border-color: color-mix(in srgb, var(--ok) 45%, transparent);
		color: var(--ok);
	}
	/* Věta, kvůli které sem člověk přišel — nahoře a čitelně. */
	.story {
		margin: 14px 0 0;
		font-size: var(--fs-2xl);
		line-height: 1.5;
	}
	.story-detail {
		margin: 8px 0 0;
		padding: 10px 12px;
		border: 1px solid var(--border);
		border-radius: var(--radius);
		background: var(--surface);
		font-family: var(--font-mono);
		font-size: var(--fs-xs);
		line-height: 1.6;
		color: var(--text-dim);
		white-space: pre-wrap;
		word-break: break-word;
	}
	.story-rep {
		margin: 8px 0 0;
		font-size: var(--fs-md);
		color: var(--warn);
	}
	.page-note {
		margin: 14px 0 0;
		font-size: var(--fs-sm);
		line-height: 1.55;
		color: var(--text-faint);
	}
	.note {
		margin: 12px 0 0;
		font-size: var(--fs-sm);
		line-height: 1.55;
		color: var(--text-faint);
	}
	.page {
		display: flex;
		flex-direction: column;
		gap: 14px;
		height: 100%;
		min-height: 0;
	}
	.head {
		display: flex;
		align-items: baseline;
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
	.refresh {
		margin-left: auto;
		background: none;
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		color: var(--text-dim);
		padding: 4px 7px;
		cursor: pointer;
		display: grid;
		place-items: center;
	}
	.refresh:hover {
		color: var(--text);
		border-color: var(--border-strong);
	}

	.cols {
		display: grid;
		/* Levý sloupec je širší, aby se značka zdroje („jen ze záznamu
		   Windows") vešla na jeden řádek vedle názvu incidentu. */
		grid-template-columns: minmax(430px, 560px) 1fr;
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
		padding: 9px 12px;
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
	.kind-ico {
		display: grid;
		place-items: center;
		filter: drop-shadow(0 0 5px color-mix(in srgb, currentColor 60%, transparent));
	}
	.kind-ico.big {
		filter: drop-shadow(0 0 8px color-mix(in srgb, currentColor 65%, transparent));
	}
	.row-main {
		display: flex;
		flex-direction: column;
		min-width: 0;
		flex: 1;
	}
	.row-title {
		display: flex;
		align-items: center;
		gap: 7px;
		font-size: var(--fs-lg);
		font-weight: 500;
	}
	/* Značka se nesmí zlomit uprostřed — buď se vejde, nebo se ořízne. */
	.row-title .src {
		flex: none;
		white-space: nowrap;
	}
	.row-culprit {
		font-size: var(--fs-sm);
		color: var(--text-dim);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.row-ts {
		font-family: var(--font-mono);
		font-size: var(--fs-2xs);
		color: var(--text-faint);
		white-space: nowrap;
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
	.d-head h2 {
		font-size: 1rem;
		font-weight: 600;
	}
	.d-ts {
		font-family: var(--font-mono);
		font-size: var(--fs-xs);
		color: var(--text-dim);
	}
	.d-grid {
		display: grid;
		grid-template-columns: repeat(2, minmax(0, 1fr));
		gap: 8px;
	}
	.d-item {
		background: var(--panel);
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		padding: 8px 10px;
		display: flex;
		flex-direction: column;
		gap: 3px;
		min-width: 0;
	}
	.d-item.wide {
		grid-column: 1 / -1;
	}
	.d-label {
		font-size: var(--fs-2xs);
		text-transform: uppercase;
		letter-spacing: 0.08em;
		color: var(--text-faint);
	}
	.d-value {
		font-size: var(--fs-lg);
	}
	.d-value.small {
		font-size: var(--fs-xs);
		word-break: break-all;
	}
	.mono {
		font-family: var(--font-mono);
	}
	.dim {
		color: var(--text-faint);
	}
	.sec {
		margin: 16px 0 8px;
		font-size: var(--fs-xs);
		text-transform: uppercase;
		letter-spacing: 0.08em;
		color: var(--text-dim);
		font-weight: 500;
	}
	.top {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	.top li {
		display: grid;
		grid-template-columns: 64px 1fr auto;
		gap: 10px;
		font-size: var(--fs-md);
		padding: 5px 10px;
		background: var(--panel);
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
	}
	.spark {
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		background: var(--panel);
		padding: 8px 10px 4px;
		margin-bottom: 6px;
		position: relative;
	}
	.spark-l {
		position: absolute;
		top: 5px;
		left: 9px;
		font-size: var(--fs-2xs);
		text-transform: uppercase;
		letter-spacing: 0.08em;
		color: var(--text-faint);
		z-index: 1;
	}
	.spark-range {
		display: flex;
		justify-content: space-between;
		font-family: var(--font-mono);
		font-size: var(--fs-2xs);
		color: var(--text-faint);
		margin-top: 4px;
	}
	/* Archiv skrytých položek: šedivý, sbalený, ale na dosah. */
	/* Prázdný seznam se skrytými pod ním — vysvětlení, ne jen mezera. */
	.list-empty {
		padding: 14px 12px;
		font-size: var(--fs-sm);
		color: var(--text-dim);
	}
	.list-empty p {
		margin: 0 0 0.35rem;
	}
	.list-empty p:last-child {
		margin-bottom: 0;
	}
	.hid-ul {
		list-style: none;
		margin: 0;
		padding: 0;
	}
	.hid-head {
		margin-top: 10px;
		border-top: 1px solid var(--border);
		padding-top: 8px;
	}
	.hid-toggle {
		display: flex;
		align-items: center;
		gap: 8px;
		width: 100%;
		padding: 7px 10px;
		border: none;
		border-radius: var(--radius-sm);
		background: none;
		color: var(--text-faint);
		font: inherit;
		font-size: var(--fs-sm);
		text-align: left;
		cursor: pointer;
	}
	.hid-toggle:hover {
		background: var(--surface-hover);
		color: var(--text-dim);
	}
	:global(.hid-caret) {
		transition: transform 0.15s ease;
		flex: none;
	}
	.hid-toggle.on :global(.hid-caret) {
		transform: rotate(90deg);
	}
	.hid-n {
		margin-left: auto;
		font-family: var(--font-mono);
		font-size: var(--fs-3xs);
		font-variant-numeric: tabular-nums;
	}
	/* Skrytý řádek nemá barvu druhu — barva by ho tahala zpátky do očí. */
	.row.hid,
	.row.hid .kind-ico {
		color: var(--text-faint);
	}
	.row.hid .row-title,
	.row.hid .row-culprit {
		color: var(--text-faint);
	}
	.row-del {
		display: grid;
		place-items: center;
		color: var(--text-faint);
		padding: 3px;
		border-radius: var(--radius-sm);
	}
	.row-del:hover {
		color: var(--danger);
		background: var(--surface-hover);
	}
	.empty.explain {
		max-width: 620px;
		line-height: 1.55;
	}
	.empty.explain p {
		margin: 0 0 10px;
	}
	.foot {
		margin-top: 14px;
		font-size: var(--fs-sm);
		color: var(--text-faint);
	}
	.empty {
		color: var(--text-faint);
		font-size: var(--fs-lg);
		padding: 18px;
	}
	.empty.small {
		padding: 8px 0;
	}
</style>
