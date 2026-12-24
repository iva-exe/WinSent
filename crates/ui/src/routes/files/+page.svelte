<script>
	import { posuvne } from '$lib/posuvne.js';
	// Disks & Files: zdraví disků (SMART), co zabírá místo a úklid.
	// Služba po startu sama zindexuje všechny NTFS svazky a najde
	// duplicity a 0bajtové soubory. Disky se jen čtou; jediný zásah na
	// stránce je přesun souboru do koše.
	import { onMount } from 'svelte';
	import { invoke } from '@tauri-apps/api/core';
	import { openMenu, akceKopirovat, oddelovac } from '$lib/itemmenu.svelte.js';
	import { getCurrentWindow } from '@tauri-apps/api/window';
	import {
		HardDrive,
		Copy,
		FileX,
		Loader,
		Trash2,
		TriangleAlert,
		FileType2,
		FolderTree
	} from 'lucide-svelte';
	import { page } from '$app/state';
	import DiskZdravi from '$lib/DiskZdravi.svelte';
	import SystemBadge from '$lib/SystemBadge.svelte';
	import SouborIkona from '$lib/SouborIkona.svelte';
	import {
		systemPathInfo,
		smiDoKose,
		titulek,
		souhrnUrovne,
		STITKY,
		infoKopie,
		infoPrazdneho
	} from '$lib/mandatory.js';
	import { prefs } from '$lib/prefs.svelte.js';
	// Pruh svazku a životnost disku na téže stupnici jako dlaždice na Home,
	// Hardware a odznak Files v postranním panelu.
	import { tempTrida, barvaTeploty, barvaZaplneni, barvaOpotrebeni } from '$lib/barvy.js';
	import { druhTeploty, fmtDisk, stavDisku, typDisku } from '$lib/smart.js';

	let volumes = $state([]);
	let health = $state([]);
	let cleanup = $state(null); // { indexing, running, report }
	let loadError = $state('');

	const ATTR_DIR = 0x10;
	const ATTR_HIDDEN = 0x2;
	const ATTR_SYSTEM = 0x4;

	function fmtSize(b) {
		if (b == null) return '—';
		if (b >= 1e9) return (b / 1e9).toFixed(1) + ' GB';
		if (b >= 1e6) return (b / 1e6).toFixed(1) + ' MB';
		if (b >= 1e3) return (b / 1e3).toFixed(0) + ' kB';
		return b + ' B';
	}
	function usedPct(v) {
		return v.total_bytes ? ((v.total_bytes - v.free_bytes) / v.total_bytes) * 100 : 0;
	}
	// Teplota disku ze SMART — stejná stupnice jako Hardware a Home, ale
	// barva až od varování. Řádek vedle je klidný údaj, ne ukazatel:
	// zelená by tu jen přidala barvu k číslu, které je v pořádku.
	function barvaTeplotyDisku(h) {
		const druh = druhTeploty(h);
		return tempTrida(h.temp_c, druh) === 'cool' ? null : barvaTeploty(h.temp_c, druh);
	}

	// Karty: fyzický disk + jeho svazky (spojené přes disk_index). Prázdná
	// čtečka karet se taky hlásí jako disk, jen bez velikosti.
	let diskCards = $derived.by(() => {
		const cards = health
			.map((h) => ({
				key: 'd' + h.index,
				model: h.model,
				health: h,
				vols: volumes.filter((v) => v.disk_index === h.index)
			}))
			.filter((c) => c.vols.length || c.health.velikost || c.health.stav);
		const orphan = volumes.filter((v) => !cards.some((c) => c.health.index === v.disk_index));
		if (orphan.length) {
			cards.push({ key: 'orphan', model: 'Ostatní svazky', health: null, vols: orphan });
		}
		return cards;
	});

	// ── Záložky a vybraný disk ───────────────────────────────────────
	const ZALOZKY = [
		['zdravi', 'Zdraví disku'],
		['misto', 'Co zabírá místo'],
		['uklid', 'Úklid']
	];
	let zalozka = $state('zdravi');
	let zvoleny = $state(page.url.searchParams.has('disk') ? Number(page.url.searchParams.get('disk')) : null);
	// Bez volby ten, který potřebuje pozornost, jinak systémový.
	let vybrany = $derived.by(() => {
		const disky = diskCards.filter((c) => c.health);
		return (
			disky.find((c) => c.health.index === zvoleny) ??
			disky.toSorted((a, b) => b.health.stav - a.health.stav).find((c) => c.health.stav > 1) ??
			disky.find((c) => c.vols.some((v) => v.letter === 'C')) ??
			disky[0] ??
			null
		);
	});
	function vyber(c) {
		if (!c.health) return;
		zvoleny = c.health.index;
		// Seznam největších věcí přejde na svazek téhož disku.
		const l = c.vols.find((v) => bigVolumes.includes(v.letter))?.letter;
		if (l) bigVolume = l;
	}

	// ── Ověření existence ─────────────────────────────────────────────
	// Report ze služby je jednorázová cache spočtená krátce po startu
	// a už se nepřepočítává (svc/daemon.rs, vlákno „cleanup"). Smazaný
	// soubor by v seznamu visel dál — ať ho uživatel smazal tlačítkem
	// koše, nebo v Průzkumníku. Ptáme se proto disku sami, jen čtení.
	let gone = $state(new Set());
	// Mimo $state: nevykresluje se, jen brání překryvu dvou kontrol.
	let checking = false;

	// Cesty, které report nabízí. Bereme i položky nad zobrazený limit —
	// po odfiltrování se do seznamu posune další v pořadí.
	function reportPaths(r) {
		if (!r) return [];
		const out = [];
		for (const [, paths] of r.dups.slice(0, 60)) out.push(...paths);
		out.push(...r.zero_byte.slice(0, 90));
		for (const [, p] of r.big_dirs) out.push(p);
		for (const [, p] of r.big_files) out.push(p);
		return [...new Set(out)];
	}

	// Set se přiřazuje celý, ne mutuje — $state Set neproxuje, takže
	// gone.add() by překreslení nespustilo.
	async function recheckGone() {
		const paths = reportPaths(cleanup?.report);
		if (!paths.length || checking) return;
		checking = true;
		try {
			const alive = await invoke('paths_exist', { paths });
			gone = new Set(paths.filter((_, i) => !alive[i]));
		} catch {
			/* když se zeptat nejde, radši neschováme nic */
		}
		checking = false;
	}

	// Filtrované pohledy. Filtr jen ubírá, takže klíče v {#each}
	// zůstávají unikátní (duplicitní klíč = tvrdá chyba v produkci).
	// Skupina, ze které zbyl jediný soubor, už duplicita není.
	let dupGroups = $derived.by(() =>
		(cleanup?.report?.dups ?? [])
			.map(([size, paths]) => [size, paths.filter((p) => !gone.has(p))])
			.filter(([, paths]) => paths.length > 1)
	);
	let zeroFiles = $derived.by(() =>
		(cleanup?.report?.zero_byte ?? []).filter((p) => !gone.has(p))
	);
	let dupWaste = $derived.by(() =>
		dupGroups.reduce((a, [size, paths]) => a + size * (paths.length - 1), 0)
	);
	// Největší soubory/složky — přepínač svazku podle dat v reportu.
	let bigVolume = $state(null);
	let bigVolumes = $derived.by(() => {
		const r = cleanup?.report;
		if (!r) return [];
		return [...new Set([...r.big_dirs, ...r.big_files].map((x) => x[0]))].sort();
	});
	let bigShown = $derived(bigVolume ?? bigVolumes[0] ?? null);
	let bigDirs = $derived.by(() =>
		(cleanup?.report?.big_dirs ?? []).filter((x) => x[0] === bigShown && !gone.has(x[1]))
	);
	let bigFiles = $derived.by(() =>
		(cleanup?.report?.big_files ?? []).filter((x) => x[0] === bigShown && !gone.has(x[1]))
	);

	let indexingDone = $derived.by(() => (cleanup?.indexing ?? []).every((i) => i[2]));

	// ── Mazání do koše (v8) — nabídka, ne výchozí cesta. Plán ukáže
	// i to, kdo soubor drží; provedení jde přes validační vrstvu.
	let delPlan = $state(null); // { plan | deny, paths, infos }
	let delBusy = $state(false);
	let delToast = $state(null);

	/// `zarad` = čím se cesta klasifikuje: duplicity a prázdné soubory
	/// mají vlastní (kopie v datech programu, značky), jinak obecná.
	/// Brána je táž jako u tlačítka v řádku — kdyby se sem někdy dostala
	/// cesta, u které tlačítko není, plán se ani nevyžádá.
	async function askDelete(paths, ev, zarad = systemPathInfo) {
		ev?.stopPropagation();
		// Během provádění plánu nový neplánovat: askDelete by po svém
		// doběhnutí shodil delBusy, ač execute ještě běží.
		if (delBusy) return;
		const infos = paths.map((p) => zarad(p));
		if (!infos.every(smiDoKose)) return;
		delBusy = true;
		try {
			const r = await invoke('plan_delete', { paths });
			delPlan = r.plan_id != null ? { plan: r, paths, infos } : { deny: r, paths, infos };
		} catch (e) {
			// Bez časovače toast („služba neběží…") visel napořád, i když
			// služba mezitím naběhla.
			delToast = { kind: 'deny', text: String(e) };
			setTimeout(() => (delToast = null), 4000);
		}
		delBusy = false;
	}

	async function confirmDelete() {
		if (!delPlan?.plan || delBusy) return;
		// Plán si podržet lokálně, po await už globální delPlan nečíst.
		// Dřív ho „Zrušit" během mazání vynulovalo, čtení `.paths` pak
		// spadlo na TypeError, ukázal se falešný chybový toast a smazaný
		// řádek zůstal v seznamu, přestože soubor v koši byl.
		const plan = delPlan;
		delBusy = true;
		try {
			// Do koše přesouvá UI pod účtem uživatele, ne služba: služba
			// běží jako SYSTEM a soubory jí končily v koši SYSTEMu, kam
			// uživatel nevidí. Služba plán jen znovu ověří a zapíše audit.
			// `aborted` = Windows se zeptaly, jestli smazat natrvalo
			// (soubor se do koše nevešel), a uživatel odmítl.
			const r = await invoke('delete_to_recycle', { planId: plan.plan.plan_id });
			delToast = r.aborted
				? { kind: 'info', text: 'zrušeno — nic se nesmazalo' }
				: r.ok
					? // Hostitel ví, kolik skončilo v koši a kolik Windows
						// smazalo natrvalo (soubor se do koše nevešel a smazání
						// jsi potvrdil v jeho dotazu) — napevno „do koše" by lhalo.
						{ kind: 'ok', text: r.detail || `přesunuto do koše (${plan.paths.length})` }
					: { kind: 'deny', text: r.detail || 'do koše se to přesunout nepodařilo' };
			// Report ze služby se mazáním nemění — řádek zmizí až tím,
			// že si sami ověříme, že soubor v koši opravdu skončil.
			load().then(recheckGone);
		} catch (e) {
			delToast = { kind: 'deny', text: String(e) };
		}
		delBusy = false;
		// Jen když se mezitím neotevřel jiný plán — ten by se jinak zavřel.
		if (delPlan === plan) delPlan = null;
		setTimeout(() => (delToast = null), 4000);
	}

	/// Co to je, jednou krátkou větou — do hlavičky menu (vejde se tam
	/// jen jeden řádek). Celé vysvětlení je v tooltipu značky, třída
	/// („spravuje Windows") u zakázaného koše.
	function hlavickaDuvodu(info) {
		if (!info) return 'Winsent neví, co to je';
		return info.reason.split(/ — |\. /)[0];
	}

	// Kontextové menu cesty (soubor, složka, duplicita).
	//
	// Celá cesta se do vyhledávače NEPOSÍLÁ — je v ní jméno uživatele
	// a struktura jeho disku. Hledá se jen jméno souboru, případně jeho
	// přípona: „co je pagefile.sys" dává smysl, „co je
	// C:\Users\Jan Novak\…" ne. U známých míst se hledá jejich jméno
	// („NVIDIA DXCache") — hash typu „a3f9….nvph" by nenašel nic.
	//
	// Koš v menu má STEJNOU bránu jako tlačítko v řádku (`smiDoKose`);
	// dřív menu zakázalo každou značku, tlačítko jen „součást Windows".
	function menuCesta(e, path, size, jeSlozka, zarad = systemPathInfo) {
		const jmeno = path.split(/[\\/]/).filter(Boolean).pop() ?? path;
		const pripona = jmeno.includes('.') ? jmeno.split('.').pop().toLowerCase() : '';
		const guard = zarad(path);
		const windows = guard?.level === 'mandatory' || guard?.level === 'managed';
		openMenu(e, {
			title: jmeno,
			subtitle: [size != null ? fmtSize(size) : '', hlavickaDuvodu(guard)]
				.filter(Boolean)
				.join(' · '),
			hledat: [guard?.hledat ?? jmeno],
			kontext: jeSlozka ? (windows ? 'složka Windows' : 'složka') : 'soubor',
			items: [
				{
					label: 'Otevřít v Průzkumníku',
					icon: 'folder',
					run: () => openPath(path)
				},
				// Složky se z UI nemažou (nevratně větší zásah než soubor
				// a ze seznamu není poznat, co v nich je).
				jeSlozka
					? null
					: {
							label: 'Přesunout do koše',
							icon: 'trash',
							danger: true,
							disabled: !smiDoKose(guard),
							hint: smiDoKose(guard) ? '' : STITKY[guard.level],
							run: () => askDelete([path], null, zarad)
						},
				pripona
					? {
							label: `Co je přípona .${pripona}?`,
							icon: 'search',
							hint: `.${pripona}`,
							run: () => invoke('search_web', { query: `přípona souboru .${pripona}` })
						}
					: null,
				oddelovac,
				akceKopirovat(jmeno, 'Kopírovat název'),
				akceKopirovat(path, 'Kopírovat celou cestu')
			]
		});
	}

	async function openPath(path) {
		try {
			await invoke('open_path', { path });
		} catch {
			/* cesta zmizela */
		}
	}

	async function load() {
		// Skryté okno (oznamovací oblast) nic neukazuje.
		if (document.hidden) return;
		try {
			const r = await invoke('query_volumes');
			volumes = r.volumes;
			health = r.health;
			loadError = '';
		} catch (e) {
			loadError = String(e);
		}
		try {
			const c = await invoke('query_cleanup');
			// Nový report = nová sada cest; ověřit hned, ne až při
			// dalším focusu, jinak by se poprvé ukázal neověřený.
			const fresh = c?.report?.finished_ts !== cleanup?.report?.finished_ts;
			cleanup = c;
			if (fresh) recheckGone();
		} catch {
			cleanup = null;
		}
	}

	// Lazy — mimo Tauri (náhled v prohlížeči) getCurrentWindow neexistuje.
	function win() {
		try {
			return getCurrentWindow();
		} catch {
			return null;
		}
	}

	onMount(() => {
		load();
		const t = setInterval(load, 4000);
		document.addEventListener('visibilitychange', load);
		// Návrat focusu do okna = uživatel se vrátil z Průzkumníku, kde
		// možná mazal. Přesnější a levnější trigger než periodický
		// dotaz: ptát se disku na stovky cest každé 4 s je buzení disku
		// bez užitku, protože dokud okno focus má, v Průzkumníku se
		// nemaže.
		let unlisten = null;
		let dead = false;
		win()
			?.onFocusChanged(({ payload: focused }) => {
				if (focused) recheckGone();
			})
			.then((f) => (dead ? f() : (unlisten = f)))
			.catch(() => {});
		return () => {
			dead = true;
			clearInterval(t);
			document.removeEventListener('visibilitychange', load);
			unlisten?.();
		};
	});
</script>

<div class="page">
	<header class="head">
		<h1>Disks & Files</h1>
	</header>

	{#if loadError}
		<p class="empty">{loadError}</p>
	{/if}

	<!-- ── Karty disků: kapacity + zdraví v jednom; klik vybere disk ── -->
	<div class="disk-grid">
		{#each diskCards as d (d.key)}
			<svelte:element
				this={d.health ? 'button' : 'div'}
				class="disk card"
				class:vybrany={d.health && d === vybrany}
				role={d.health ? null : 'group'}
				aria-pressed={d.health ? d === vybrany : null}
				onclick={() => vyber(d)}
			>
				<span class="d-head">
					<HardDrive size={18} />
					<span class="d-model" title={d.model}>{d.model}</span>
				</span>
				{#if d.health}
					<span class="d-head">
						<span class="d-typ">{typDisku(d.health)}{d.health.velikost ? ` · ${fmtDisk(d.health.velikost)}` : ''}</span>
						<span class="d-stav">
							{#if d.health.temp_c != null}
								<span style:color={barvaTeplotyDisku(d.health)}>{d.health.temp_c} °C</span>
							{/if}
							{#if d.health.stav}
								<span class="d-puntik" style:color={barvaOpotrebeni(d.health)}>
									<i></i>{stavDisku(d.health).text}
								</span>
							{:else}
								<span class="dim" title={d.health.bez_smart}>{d.health.spi ? 'spí' : 'SMART —'}</span>
							{/if}
						</span>
					</span>
				{/if}
				{#each d.vols as v (v.letter)}
					{@const pct = usedPct(v)}
					<span class="vol-row">
						<span class="vol-letter mono">{v.letter}:</span>
						<span class="vol-label">{v.label || 'Místní disk'}</span>
						<span class="vol-nums mono"><b>{fmtSize(v.free_bytes)} volných</b></span>
						<span class="bar"
							><span class="bar-fill" style:width="{pct}%" style:background={barvaZaplneni(pct)}
							></span></span
						>
						<span class="vol-pod mono">
							<span>{v.fs}</span>
							<span>{fmtSize(v.total_bytes - v.free_bytes)} / {fmtSize(v.total_bytes)}</span>
						</span>
					</span>
				{/each}
			</svelte:element>
		{/each}
	</div>

	<div class="zalozky" use:posuvne={{ druh: 'plocha' }}>
		{#each ZALOZKY as [id, nazev] (id)}
			<button class:active={zalozka === id} onclick={() => (zalozka = id)}>
				{nazev}
				{#if id === 'uklid'}
					{#if (cleanup?.indexing?.length && !indexingDone) || cleanup?.running}
						<Loader size={13} class="ico-spin" />
					{:else if dupWaste > 0}
						<em>~{fmtSize(dupWaste)}</em>
					{/if}
				{/if}
			</button>
		{/each}
	</div>

	{#if zalozka === 'zdravi'}
		{#if vybrany}
			<DiskZdravi d={vybrany.health} {volumes} />
		{:else if !loadError}
			<p class="empty">Čekám na disky…</p>
		{/if}
	{/if}

	<!-- ── Co zabírá nejvíc místa ── -->
	{#if zalozka === 'misto' && !bigVolumes.length}
		<p class="empty">
			{cleanup?.report ? 'Analýza nic velkého nenašla.' : 'Seznam přijde, až služba projde disky.'}
		</p>
	{/if}
	{#if zalozka === 'misto' && bigVolumes.length}
		<section class="card">
			<div class="c-head">
				<span class="label-tech">// co zabírá nejvíc místa</span>
				<div class="vol-seg" use:posuvne={{ druh: 'plocha' }}>
					{#each bigVolumes as l (l)}
						<button class:active={bigShown === l} onclick={() => (bigVolume = l)}>{l}:</button>
					{/each}
				</div>
			</div>
			<div class="c-cols">
				<div class="c-block tall">
					<h3><FolderTree size={15} /> Největší složky <em>{bigDirs.length}</em></h3>
					<!-- U složek koš schválně NENÍ: smazat celou složku je
					     nevratně větší zásah než smazat soubor a ze seznamu
					     není poznat, co všechno v ní je. Klik otevře složku
					     v Průzkumníku, kde uživatel vidí obsah. -->
					{#each bigDirs as [, path, size] (path)}
						{@const guard = systemPathInfo(path)}
						<button class="row" onclick={() => openPath(path)} oncontextmenu={(e) => menuCesta(e, path, size, true)} title="Otevřít v Průzkumníku">
							<span class="r-path mono">{path}</span>
							{#if guard}<SystemBadge compact level={guard.level} certainty={guard.certainty} title={titulek(guard)} />{/if}
							<span class="r-size mono">{fmtSize(size)}</span>
						</button>
					{/each}
				</div>
				<div class="c-block tall">
					<h3><FileType2 size={15} /> Největší soubory <em>{bigFiles.length}</em></h3>
					{#each bigFiles as [, path, size] (path)}
						{@const guard = systemPathInfo(path)}
						<div class="row-wrap">
							<button class="row" onclick={() => openPath(path)} oncontextmenu={(e) => menuCesta(e, path, size, false)} title="Otevřít v Průzkumníku">
								<SouborIkona cesta={path} size={14} />
								<span class="r-path mono">{path}</span>
								{#if guard}<SystemBadge compact level={guard.level} certainty={guard.certainty} title={titulek(guard)} />{/if}
								<span class="r-size mono">{fmtSize(size)}</span>
							</button>
							<!-- Koš jen tam, kde smazání nic nerozbije; u ostatních
							     značka říká, jak místo uvolnit správně. Prázdné
							     místo drží sloupec velikostí zarovnaný. -->
							{#if smiDoKose(guard)}
								<button
									class="del-btn"
									title="Přesunout do koše (jde vrátit)"
									onclick={(ev) => askDelete([path], ev)}
								>
									<Trash2 size={14} />
								</button>
							{:else}
								<span class="del-gap"></span>
							{/if}
						</div>
					{/each}
				</div>
			</div>
			<!-- Legenda k oběma sloupcům. Největší položky na disku jsou
			     skoro vždy systémové nebo kontejnery (profil, AppData);
			     bez tohohle to vypadá jako seznam smetí k úklidu. „Bez
			     značky" NEZNAMENÁ „tvoje data": značku dostane jen to, co
			     Winsent opravdu zná. -->
			<p class="note big legend">
				<span><SystemBadge compact /> součást Windows — nemazat</span>
				<span><SystemBadge compact level="managed" /> spravuje Windows — místo uvolní jeho nástroj (Vyčištění disku, Ochrana systému, koš)</span>
				<span><SystemBadge compact level="kontejner" /> nemazat celé — velikost je součet obsahu, rozklikni</span>
				<span><SystemBadge compact level="aplikace" /> patří programu — odebírá se odinstalací nebo v programu</span>
				<span><SystemBadge compact level="data" /> tvoje data — smazat jde, ale přijdeš o ně</span>
				<span><SystemBadge compact level="cache" certainty="high" /> mezipaměť — smazat jde, vytvoří se znovu (tlumeně: obvykle bezpečné, výrobce to nepotvrzuje)</span>
				<span>bez značky = Winsent neví, co to je — nemaž, dokud si nejsi jistý.</span>
				<span>Po najetí myší na značku je vidět, o co přesně jde a jak místo uvolnit správně.</span>
			</p>
		</section>
	{/if}


	<!-- ── Úklid: progres indexace + výsledky analýzy ── -->
	{#if zalozka === 'uklid'}
	<section class="card cleanup">
		<div class="c-head">
			<span class="label-tech">// úklid disků</span>
			{#if cleanup?.indexing?.length && !indexingDone}
				<span class="c-status">
					<Loader size={15} class="ico-spin" />
					indexuji disky —
					{#each cleanup.indexing as [l, n, done, err] (l)}
						<span class="mono" class:err={!!err}>{l}: {done ? '✓' : n.toLocaleString('cs-CZ')}</span>
					{/each}
				</span>
			{:else if cleanup?.running}
				<span class="c-status"><Loader size={15} class="ico-spin" /> analyzuji obsah disků…</span>
			{:else if cleanup?.report}
				<span class="c-status dim">
					analýza hotová · v duplicitách zbytečně ~{fmtSize(dupWaste)}
				</span>
			{:else}
				<span class="c-status dim">služba analýzu spustí sama krátce po startu…</span>
			{/if}
		</div>

		<!-- Svazky, které nešly zindexovat — s důvodem, ne mlčky. -->
		{#each (cleanup?.indexing ?? []).filter((i) => i[3]) as [l, , , err] (l)}
			<p class="idx-err">
				<TriangleAlert size={15} />
				<b>{l}:</b> disk nebylo možné prohledat — {err}
			</p>
		{/each}

		{#if cleanup?.report}
			{@const r = cleanup.report}
			<div class="c-cols">
				<!-- Duplicity -->
				<div class="c-block">
					<h3>
						<Copy size={15} /> Duplicity — {dupGroups.length} skupin, {fmtSize(dupWaste)} navíc
					</h3>
					{#if dupGroups.length === 0}
						<p class="note">žádné duplicitní soubory (média/archivy/dokumenty ≥ 1 MB)</p>
					{:else}
						<ul class="dup-list">
							{#each dupGroups.slice(0, 40) as [size, paths], gi (gi)}
								<li>
									<span class="dup-size mono">{fmtSize(size)} × {paths.length}</span>
									<!-- Kopie v datech programu nejsou smetí: každou
									     používá jiný profil nebo program (infoKopie). -->
									{#each paths as p (p)}
										{@const guard = infoKopie(p)}
										<div class="row-wrap">
											<button class="row" onclick={() => openPath(p)} oncontextmenu={(e) => menuCesta(e, p, size, false, infoKopie)}>
												<SouborIkona cesta={p} size={14} />
												<span class="r-path mono">{p}</span>
												{#if guard}<SystemBadge compact level={guard.level} certainty={guard.certainty} title={titulek(guard)} />{/if}
											</button>
											{#if smiDoKose(guard)}
												<button
													class="del-btn"
													title="Přesunout do koše (jde vrátit)"
													onclick={(ev) => askDelete([p], ev, infoKopie)}
												>
													<Trash2 size={14} />
												</button>
											{:else}
												<span class="del-gap"></span>
											{/if}
										</div>
									{/each}
								</li>
							{/each}
						</ul>
					{/if}
				</div>

				<!-- 0bajtové — ve výchozím stavu se blok NEUKAZUJE vůbec.
				     Prázdný soubor sám o sobě není smetí (zámky, značky,
				     rozdělaná stahování), tak se nenabízí k úklidu, dokud
				     si to uživatel nezapne v Settings. Sloupec duplicit se
				     pak roztáhne přes celou šířku sám — .c-cols je grid
				     s auto-fit. -->
				{#if prefs.showZeroByte}
					<div class="c-block">
						<h3><FileX size={15} /> Prázdné soubory (0 B) — {zeroFiles.length}</h3>
						{#if zeroFiles.length === 0}
							<p class="note">žádné prázdné soubory v profilech</p>
						{:else}
							<!-- Prázdný neznamená zbytečný: značky (__init__.py,
							     .gitkeep, zámky) programy potřebují (infoPrazdneho). -->
							{#each zeroFiles.slice(0, 60) as p (p)}
								{@const guard = infoPrazdneho(p)}
								<div class="row-wrap">
									<button class="row" onclick={() => openPath(p)} oncontextmenu={(e) => menuCesta(e, p, null, false, infoPrazdneho)}>
										<SouborIkona cesta={p} size={14} />
										<span class="r-path mono">{p}</span>
										{#if guard}<SystemBadge compact level={guard.level} certainty={guard.certainty} title={titulek(guard)} />{/if}
									</button>
									{#if smiDoKose(guard)}
										<button
											class="del-btn"
											title="Přesunout do koše (jde vrátit)"
											onclick={(ev) => askDelete([p], ev, infoPrazdneho)}
										>
											<Trash2 size={14} />
										</button>
									{:else}
										<span class="del-gap"></span>
									{/if}
								</div>
							{/each}
						{/if}
					</div>
				{/if}
			</div>
			<p class="note big">
				Winsent ukáže, co zabírá místo — mazat necháme na tobě. Klik otevře složku
				v Průzkumníku, kde soubor uvidíš v kontextu a smažeš vědomě. Žádná appka
				za tebe nemá rozhodovat, co je tvoje data a co smetí. Když si přesto chceš
				nechat pomoct, ikona koše u položky ji přesune do tvého koše — odkud jde vrátit.
				U věcí Windows a programů koš není; jejich značka říká, jak místo uvolnit správně.
			</p>
		{/if}
	</section>
	{/if}

	<!-- ── Přesun do koše: plán → potvrzení (v8, T1) ── -->
	{#if delPlan}
		<!-- Během mazání se dialog zavřít nedá: „zrušení" by vypadalo
		     jako zrušení, ale mazání už běží a stejně se provede. -->
		<div
			class="dlg-backdrop"
			role="presentation"
			onclick={() => {
				if (!delBusy) delPlan = null;
			}}
			onkeydown={() => {}}
		>
			<div class="dlg" role="dialog" onclick={(e) => e.stopPropagation()} onkeydown={() => {}}>
				{#if delPlan.deny}
					<h2>Nelze smazat</h2>
					<p class="d-why">{delPlan.deny.deny_reason}</p>
					<div class="d-actions">
						<button class="d-btn" onclick={() => (delPlan = null)}>Zavřít</button>
					</div>
				{:else}
					<h2>Přesunout do koše?</h2>
					<!-- Co to je, ještě před potvrzením: třída, důvod, co udělat
					     předtím a správná cesta. U tvých dat a u neznámých
					     souborů je to varování — koš tam je, ale ne naslepo. -->
					{#each delPlan.paths as p, i (p)}
						{@const info = delPlan.infos?.[i] ?? null}
						<div class="d-class">
							{#if info}
								<span class="d-class-head">
									<SystemBadge level={info.level} certainty={info.certainty} title={titulek(info)} />
									<span class:warn={info.level === 'data' || (info.level === 'cache' && info.certainty !== 'high')}>
										{souhrnUrovne(info.level, info.certainty)}
									</span>
								</span>
								<p>{info.reason}</p>
								{#if info.condition}<p><b>Předtím:</b> {info.condition}</p>{/if}
								{#if info.tool}<p><b>Správná cesta:</b> {info.tool}</p>{/if}
							{:else}
								<p class="warn d-class-head"><TriangleAlert size={14} /> {souhrnUrovne(null)}.</p>
							{/if}
						</div>
					{/each}
					<ul class="d-steps">
						{#each delPlan.plan.steps as s, i (i)}
							<li class:warn={s.description.startsWith('pozor')}>{s.description}</li>
						{/each}
					</ul>
					<p class="d-note">
						Soubor půjde do tvého koše, odkud ho jde kdykoli vrátit. Když se do koše
						nevejde, Windows se nejdřív zeptají, jestli ho smazat natrvalo.
					</p>
					<div class="d-actions">
						<button class="d-btn" disabled={delBusy} onclick={() => (delPlan = null)}>Zrušit</button>
						<button class="d-btn primary" disabled={delBusy} onclick={confirmDelete}>
							{delBusy ? 'mažu…' : 'Do koše'}
						</button>
					</div>
				{/if}
			</div>
		</div>
	{/if}
	{#if delToast}
		<div class="dlg-toast {delToast.kind}">{delToast.text}</div>
	{/if}
</div>

<style>
	.page {
		display: flex;
		flex-direction: column;
		gap: 14px;
		height: 100%;
		min-height: 0;
		overflow-y: auto;
	}
	.head {
		display: flex;
		align-items: baseline;
		gap: 12px;
	}
	.head h1 {
		font-size: 1.2rem;
		font-weight: 600;
	}
	.card {
		border: 1px dashed var(--border);
		border-radius: var(--radius);
		background: var(--surface);
		padding: 14px 16px;
	}

	/* Karty disků — plná šířka, responsivní grid. */
	.disk-grid {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(270px, 1fr));
		gap: 10px;
	}
	.disk {
		display: flex;
		flex-direction: column;
		gap: 10px;
		min-width: 0;
		text-align: left;
		color: var(--text);
		font: inherit;
		transition:
			border-color 140ms,
			background 140ms;
	}
	button.disk {
		cursor: pointer;
	}
	button.disk:hover {
		background: var(--surface-hover);
	}
	.disk.vybrany {
		border-style: solid;
		border-color: var(--border-strong);
		background: var(--surface-hover);
	}
	.d-head {
		display: flex;
		align-items: center;
		gap: 10px;
		min-width: 0;
	}
	.d-model {
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		font-weight: 600;
		font-size: var(--fs-xl);
	}
	.d-typ {
		font-size: var(--fs-sm);
		color: var(--text-faint);
	}
	.d-stav {
		display: flex;
		align-items: center;
		gap: 12px;
		margin-left: auto;
		font-family: var(--font-mono);
		font-size: var(--fs-sm);
	}
	.d-puntik {
		display: flex;
		align-items: center;
		gap: 6px;
	}
	.d-puntik i {
		width: 7px;
		height: 7px;
		border-radius: 50%;
		background: currentColor;
	}
	.vol-row {
		display: grid;
		grid-template-columns: auto 1fr auto;
		gap: 5px 10px;
		align-items: baseline;
	}
	.vol-letter {
		font-weight: 500;
	}
	.vol-label {
		font-size: var(--fs-md);
		color: var(--text-dim);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.vol-pod {
		grid-column: 1 / -1;
		display: flex;
		justify-content: space-between;
		font-size: var(--fs-2xs);
		color: var(--text-faint);
	}
	.bar {
		grid-column: 1 / -1;
		height: 6px;
		border-radius: 4px;
		background: var(--surface-hover);
		overflow: hidden;
		display: block;
	}
	.bar-fill {
		display: block;
		height: 100%;
		border-radius: 4px;
	}
	.vol-nums {
		font-size: var(--fs-xs);
		color: var(--text-dim);
		text-align: right;
		white-space: nowrap;
	}
	.vol-nums b {
		color: var(--text);
		font-weight: 500;
	}

	.zalozky {
		display: flex;
		align-self: flex-start;
		gap: 2px;
		border: 1px solid var(--border);
		border-radius: var(--radius);
		padding: 3px;
	}
	.zalozky button {
		display: flex;
		align-items: center;
		gap: 8px;
		background: none;
		border: none;
		color: var(--text-dim);
		font: inherit;
		font-size: var(--fs-md);
		padding: 5px 14px;
		border-radius: var(--radius-sm);
		cursor: pointer;
	}
	.zalozky button.active {
		color: var(--text);
	}
	.zalozky em {
		font-style: normal;
		font-family: var(--font-mono);
		font-size: var(--fs-2xs);
		color: var(--text-faint);
	}

	/* Úklid */
	.c-head {
		display: flex;
		align-items: center;
		gap: 14px;
		flex-wrap: wrap;
	}
	.c-status {
		display: flex;
		align-items: center;
		gap: 8px;
		font-size: var(--fs-lg);
		color: var(--text-dim);
	}
	.vol-seg {
		display: flex;
		gap: 2px;
		margin-left: auto;
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		padding: 2px;
	}
	.vol-seg button {
		background: none;
		border: none;
		color: var(--text-dim);
		font: inherit;
		font-family: var(--font-mono);
		font-size: var(--fs-sm);
		padding: 3px 10px;
		border-radius: 3px;
		cursor: pointer;
	}
	.vol-seg button.active {
		background: var(--surface-hover);
		color: var(--text);
	}
	/* Scoped, ne :global(.spin): globální pravidlo téhle třídy točilo
	   i tlačítko obnovení v Programs, které má tutéž třídu — a tam se
	   měla točit jen ikona, ne celý rámeček. */
	:global(.c-status .ico-spin),
	:global(.zalozky .ico-spin) {
		animation: spin 1.1s linear infinite;
	}
	@keyframes spin {
		to {
			transform: rotate(360deg);
		}
	}
	.c-cols {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(340px, 1fr));
		gap: 14px;
		margin-top: 12px;
	}
	.c-block h3 {
		display: flex;
		align-items: center;
		gap: 7px;
		font-size: var(--fs-md);
		text-transform: uppercase;
		letter-spacing: 0.06em;
		color: var(--text-dim);
		font-weight: 500;
		margin: 0 0 8px;
	}
	.c-block.tall {
		max-height: 60vh;
	}
	.c-block {
		min-width: 0;
		max-height: 44vh;
		overflow-y: auto;
		scrollbar-gutter: stable;
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		background: var(--panel);
		padding: 10px 12px;
	}
	.dup-list {
		list-style: none;
		margin: 0;
		padding: 0;
	}
	.dup-list li {
		border-bottom: 1px dashed var(--border);
		padding: 5px 0;
	}
	.dup-size {
		font-size: var(--fs-sm);
		color: var(--warn);
	}
	.row {
		width: 100%;
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 4px 2px;
		background: none;
		border: none;
		color: var(--text);
		font: inherit;
		cursor: pointer;
		text-align: left;
	}
	.row:hover {
		background: var(--surface-hover);
	}
	.r-path {
		flex: 1;
		font-size: var(--fs-md);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		direction: rtl;
		text-align: left;
	}
	.r-size {
		font-size: var(--fs-sm);
		color: var(--text-dim);
	}
	.note {
		font-size: var(--fs-xs);
		color: var(--text-faint);
		margin: 6px 0 0;
	}
	.c-block h3 em {
		font-style: normal;
		font-family: var(--font-mono);
		font-size: var(--fs-2xs);
		color: var(--text-faint);
	}
	.idx-err {
		display: flex;
		align-items: center;
		gap: 8px;
		margin: 10px 0 0;
		font-size: var(--fs-md);
		color: var(--warn);
	}
	.mono.err {
		color: var(--warn);
	}
	.note.big {
		font-size: var(--fs-md);
		margin-top: 12px;
	}

	/* Řádek s cestou + tlačítko koše (mazání je nabídka, ne
	   hlavní cesta — ta zůstává „otevřít složku"). */
	.row-wrap {
		display: flex;
		align-items: center;
		gap: 4px;
	}
	.row-wrap .row {
		flex: 1;
		min-width: 0;
	}
	.del-btn {
		flex: none;
		background: none;
		border: none;
		color: var(--text-faint);
		padding: 3px 5px;
		border-radius: var(--radius-sm);
		cursor: pointer;
		display: grid;
		place-items: center;
	}
	.del-btn:hover {
		color: var(--danger);
		background: var(--surface-hover);
	}
	/* Místo po koši u řádků, které se mazat nedají — velikosti pod
	   sebou pak zůstanou v jednom sloupci (šířka = ikona + padding). */
	.del-gap {
		flex: none;
		width: 24px;
	}
	/* Legenda značek: každá položka drží pohromadě, řádky se lámou
	   mezi nimi, ne uprostřed ikony a jejího popisu. */
	.legend {
		display: flex;
		flex-wrap: wrap;
		gap: 4px 16px;
	}
	.legend span {
		display: inline-flex;
		align-items: center;
		gap: 5px;
	}

	/* Dialog potvrzení (stejný jazyk jako v Tasks) */
	.dlg-backdrop {
		position: fixed;
		inset: 0;
		background: rgba(8, 9, 11, 0.62);
		display: grid;
		place-items: center;
		z-index: 40;
	}
	.dlg {
		width: min(560px, 90vw);
		background: #16171c;
		border: 1px solid var(--border-strong);
		border-radius: var(--radius-lg);
		padding: 20px 22px;
	}
	.dlg h2 {
		font-size: 1.05rem;
		margin-bottom: 10px;
	}
	.d-steps {
		list-style: none;
		margin: 0 0 12px;
		padding: 0;
		max-height: 40vh;
		overflow-y: auto;
		font-size: var(--fs-lg);
	}
	.d-steps li {
		padding: 5px 0;
		border-bottom: 1px dashed var(--border);
		word-break: break-all;
	}
	.d-steps li.warn {
		color: var(--warn);
	}
	.d-why {
		color: var(--danger);
		font-size: var(--fs-xl);
		margin-bottom: 12px;
	}
	/* Třída souboru v dialogu: co to je a jak s tím správně. */
	.d-class {
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		background: var(--surface);
		padding: 8px 10px;
		margin-bottom: 10px;
		font-size: var(--fs-md);
		color: var(--text-dim);
	}
	.d-class p {
		margin: 4px 0 0;
	}
	.d-class b {
		color: var(--text);
		font-weight: 500;
	}
	.d-class-head {
		display: flex;
		align-items: center;
		gap: 8px;
		color: var(--text);
	}
	.d-class .warn {
		color: var(--warn);
	}
	.d-note {
		font-size: var(--fs-sm);
		color: var(--text-faint);
		margin-bottom: 14px;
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
	.d-btn:hover {
		border-color: var(--border-strong);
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
	.dlg-toast.info {
		color: var(--text-dim);
	}

	.mono {
		font-family: var(--font-mono);
	}
	.dim {
		color: var(--text-faint);
	}
	.empty {
		color: var(--text-faint);
		font-size: var(--fs-xl);
		padding: 12px;
	}
</style>
