<script>
	import { posuvne } from '$lib/posuvne.js';
	// Dev tools → Projekty. Seznam místních projektů (hledá je hostitel
	// v indexu souborů služby — žádné procházení disku) a detail: stav
	// gitu, strom souborů se značkami změn a graf historie. Všechno jen
	// čte; git se nikdy nefetchuje, „napřed/pozadu" je proto vůči stavu
	// z posledního fetch, který udělal sám uživatel.
	import { onMount, untrack } from 'svelte';
	import { invoke } from '@tauri-apps/api/core';
	import {
		FolderGit2,
		Folder,
		RefreshCw,
		GitBranch,
		FolderSearch,
		GitCompare,
		CodeXml,
		SquareTerminal,
		ExternalLink,
		Copy,
		FolderOpen,
		ChevronDown
	} from 'lucide-svelte';
	import { goto } from '$app/navigation';
	import DevSekce from '$lib/DevSekce.svelte';
	import DevConsole from '$lib/DevConsole.svelte';
	import DevIkona from '$lib/DevIkona.svelte';
	import { symbolSady, symbolBalicku, symbolSouboru } from '$lib/symboly.js';
	import SymIkona from '$lib/SymIkona.svelte';
	import ZalozniIkona from '$lib/ZalozniIkona.svelte';
	import AppIcon from '$lib/AppIcon.svelte';
	import DevStrom from '$lib/DevStrom.svelte';
	import DevGitGraf from '$lib/DevGitGraf.svelte';
	import { openMenu, akceKopirovat, oddelovac } from '$lib/itemmenu.svelte.js';
	import {
		projekty,
		nacistProjekty,
		nacistDetail,
		kdyzViditelne,
		STACKY,
		STAV_BARVA,
		STAV_POPIS,
		pocet,
			fmtPred,
			fmtDatum,
			PREHLED_GITU,
			gitPrehled,
			nacistGitPrehled,
			akceProjektu,
			nacistAkce,
			otevritProjektV,
			procesyProjektu,
			nacistProcesy
		} from '$lib/devdata.svelte.js';
		import { konzoleProjektu } from '$lib/devtools.svelte.js';

		const REZIMY = [
			{ id: 'vse', label: 'vše' },
			{ id: 'zmeny', label: 'se změnami', test: (p) => p.git?.dirty },
			{ id: 'napred', label: 'neodeslané', test: (p) => (p.git?.ahead ?? 0) > 0 },
			{ id: 'bezgitu', label: 'bez gitu', test: (p) => !p.git }
		];
		const poctyRezimu = $derived(
			Object.fromEntries(
				REZIMY.filter((r) => r.test).map((r) => [r.id, (projekty.dto?.projects ?? []).filter(r.test).length])
			)
		);

		let skupiny = $derived.by(() => {
			const f = projekty.filter.trim().toLowerCase();
			const r = REZIMY.find((x) => x.id === projekty.rezim)?.test;
			const list = (projekty.dto?.projects ?? []).filter(
				(p) =>
					(!r || r(p)) &&
					(!f ||
						p.name.toLowerCase().includes(f) ||
						p.path.toLowerCase().includes(f) ||
						p.stacks.some((s) => (STACKY[s]?.label ?? s).toLowerCase().includes(f)))
			);
		return [
			{ id: 'git', label: 'Git repozitáře', items: list.filter((p) => p.git) },
			{ id: 'bez', label: 'Bez gitu', items: list.filter((p) => !p.git) }
		].filter((g) => g.items.length);
	});

	let vybrany = $derived((projekty.dto?.projects ?? []).find((p) => p.id === projekty.vybrany) ?? null);
	let detail = $derived(vybrany ? (projekty.detaily.get(vybrany.id) ?? null) : null);
	let nacitaTenhle = $derived(!!vybrany && projekty.nacitaDetail === vybrany.id);

	// Detail se čte při výběru projektu (a jen jednou — pak z paměti).
	$effect(() => {
		const id = vybrany?.id;
		if (id) untrack(() => nacistDetail(id));
	});

	onMount(() => kdyzViditelne(() => nacistProjekty(false)));

	// Co jde s projektem otevřít (IDE, terminál, web repozitáře) —
	// jeden levný dotaz při výběru, nic se nespouští.
	$effect(() => {
		const id = vybrany?.id;
		if (id) untrack(() => nacistAkce(id));
	});
	let akce = $derived(vybrany ? (akceProjektu[vybrany.id] ?? null) : null);
	// Chyba patří projektu, kterého se akce týkala: ukáže se jen v jeho
	// detailu. Akce z nabídky jiného než vybraného projektu, která selže,
	// ten projekt vybere — jinak by chybu nebylo kde vidět.
	let chyba = $state(null);
	let chybaAkce = $derived(chyba && chyba.id === vybrany?.id ? chyba.text : '');
	async function otevritV(co, ide = null, id = vybrany?.id) {
		chyba = null;
		try {
			await otevritProjektV(id, co, ide);
		} catch (e) {
			chyba = { id, text: String(e) };
			if (id && id !== projekty.vybrany) projekty.vybrany = id;
		}
	}
	let ideTitulek = $derived(
		akce?.ide
			? `Otevřít projekt v ${akce.ide.name}${akce.ide.why ? ` (${akce.ide.why})` : ''}`
			: 'Otevřít projekt ve výchozí aplikaci pro zdrojové soubory'
	);
	/// Ostatní nalezená IDE — na šipku vedle tlačítka IDE.
	function menuIde(e) {
		const p = vybrany;
		openMenu(e, {
			title: 'Otevřít v…',
			subtitle: p.name,
			hledat: [akce?.ide?.name ?? ''],
			items: [akce?.ide, ...(akce?.ides ?? [])].filter(Boolean).map((i) => ({
				label: i.name,
				icon: 'app',
				hint: i.id === akce?.ide?.id ? 'doporučené' : '',
				run: () => otevritV('ide', i.id, p.id)
			}))
		});
	}

	// Programy, které z projektu běží: při výběru projektu a na tlačítko.
	$effect(() => {
		const id = vybrany?.id;
		if (id) untrack(() => nacistProcesy(id));
	});
	let proc = $derived(vybrany ? (procesyProjektu[vybrany.id] ?? null) : null);
	const doProcesu = (p) => goto(`/tasks?hl=${encodeURIComponent(p.identity_key)}&pid=${p.pid}`);
	const DUVOD = { exe: 'program z projektu', cmd: 'spuštěno se souborem projektu' };
	async function kopirovatCestu() {
		try {
			await navigator.clipboard.writeText(vybrany.path);
		} catch {
			/* schránka nedostupná */
		}
	}

	let prehledOtevren = $derived(projekty.vybrany === PREHLED_GITU);
	$effect(() => {
		if (prehledOtevren) untrack(() => kdyzViditelne(() => nacistGitPrehled(false)));
	});
	let prehledSouhrn = $derived.by(() => {
		const r = gitPrehled.dto?.repos ?? [];
		return {
			napred: r.filter((x) => (x.status?.ahead ?? 0) > 0 || x.branches.some((b) => b.ahead > 0)).length,
			zmeny: r.filter((x) => x.status?.dirty).length,
			bezUpstreamu: r.filter((x) => x.branches.some((b) => !b.upstream)).length
		};
	});
	let prehledRepa = $derived(
		(gitPrehled.dto?.repos ?? []).toSorted(
			(a, b) => (b.branches[0]?.ts ?? 0) - (a.branches[0]?.ts ?? 0)
		)
	);
	function otevritProjekt(id) {
		projekty.vybrany = id;
	}

	let konzoleP = $derived(vybrany ? konzoleProjektu(vybrany.id) : null);

	function zmenyText(s) {
		if (!s?.dirty) return '';
		const c = [];
		if (s.staged) c.push(`${s.staged} připraveno`);
		if (s.modified) c.push(`${s.modified} změněno`);
		if (s.untracked) c.push(`${s.untracked} nesledováno`);
		if (s.conflicts) c.push(`${pocet(s.conflicts, 'konflikt', 'konflikty', 'konfliktů')}`);
		return c.join(' · ');
	}

	function vetev(g) {
		if (!g) return '';
		if (g.detached) return g.oid ? `odpojená HEAD ${g.oid.slice(0, 7)}` : 'odpojená HEAD';
		return g.branch ?? '';
	}

	/// Kontextová nabídka projektu (seznam i hlavička detailu). Spouští
	/// jen hostitel podle id projektu, nic z textu nabídky. Co jde otevřít
	/// (IDE, web), se u nevybraného projektu nejdřív načte.
	async function menuProjektu(e, p) {
		if (!akceProjektu[p.id]) {
			// Synchronně, dřív než await: jinak vyskočí nabídka WebView.
			e.preventDefault();
			e.stopPropagation();
			await nacistAkce(p.id);
		}
		const a = akceProjektu[p.id];
		openMenu(e, {
			title: p.name,
			subtitle: p.path,
			hledat: [p.name],
			items: [
				{
					label: a?.ide ? `IDE (${a.ide.name})` : 'IDE',
					icon: 'app',
					run: () => otevritV('ide', a?.ide?.id ?? null, p.id)
				},
				{ label: 'Terminál', icon: 'app', run: () => otevritV('terminal', null, p.id) },
				{ label: 'Složka', icon: 'folder', run: () => otevritV('folder', null, p.id) },
				a?.remote && { label: 'Web', icon: 'web', hint: a.remote, run: () => otevritV('remote', null, p.id) },
				oddelovac,
				akceKopirovat(p.path, 'Kopírovat cestu'),
				p.git && { label: 'Obnovit git stav', icon: 'info', run: () => nacistDetail(p.id, true) }
			]
		});
	}

	function menuProcesu(e, p) {
		openMenu(e, {
			title: p.name,
			subtitle: `PID ${p.pid}`,
			hledat: [p.name],
			items: [
				{ label: 'Zobrazit v Procesech', icon: 'cpu', run: () => doProcesu(p) },
				akceKopirovat(p.name),
				p.detail && akceKopirovat(p.detail, 'Kopírovat cestu v projektu')
			]
		});
	}

	async function otevrit(path) {
		try {
			await invoke('open_path', { path });
		} catch {
			/* složka mezitím zmizela */
		}
	}

	// ── Moduly a zdraví projektu (data v devdata.svelte.js → moduly) ──
	import { ShieldAlert, PackageSearch, HardDrive, Eraser, LoaderCircle } from 'lucide-svelte';
	import { moduly, nacistModuly, zdraviProjektu, STAV_MODULU, fmtVelikost } from '$lib/devdata.svelte.js';
	import { otevritKonzoliProjektu } from '$lib/devtools.svelte.js';

	let mod = $derived(vybrany ? (moduly.mapa.get(vybrany.id) ?? null) : null);
	let modNacita = $derived(!!vybrany && moduly.nacita === vybrany.id);
	let zdr = $derived(vybrany ? (moduly.zdravi.get(vybrany.id) ?? {}) : {});
	let zdrChyby = $derived(vybrany ? (moduly.chyby.get(vybrany.id) ?? {}) : {});
	const bezi = (co) => !!vybrany && moduly.bezi.has(`${vybrany.id}|${co}`);

	// Moduly se čtou při otevření projektu (jen soubory, žádný npm).
	$effect(() => {
		const id = vybrany?.id;
		if (id) untrack(() => nacistModuly(id));
	});

	const SEKCE = { dev: 'dev', build: 'build', optional: 'volitelná', workspace: 'workspace' };
	const DRUH_MANIFESTU = { npm: 'npm', cargo: 'cargo', python: 'pip', maven: 'maven', gradle: 'gradle' };
	/// Ikona manifestu: správce podle zámku, jinak jazyk.
	const IKONA_MANIFESTU = { cargo: 'rust', python: 'python', maven: 'java', gradle: 'java' };
	const ikonaManifestu = (m) =>
		m.kind === 'npm' ? (['npm', 'pnpm', 'yarn', 'bun'].includes(m.manager) ? m.manager : 'node') : IKONA_MANIFESTU[m.kind];
	const problemu = (m) => m.deps.filter((d) => d.status === 'missing' || d.status === 'mismatch').length;
	const SLOZKA = {
		node_modules: 'balíčky Node.js',
		target: 'sestavení Rustu',
		venv: 'virtuální prostředí Pythonu'
	};
	const ZAVAZNOST = {
		critical: 'kritická',
		high: 'vysoká',
		moderate: 'střední',
		low: 'nízká',
		info: 'info',
		warning: 'varování'
	};

	/// Úklid nikdy neběží sám: příkaz se jen předvyplní do konzole projektu
	/// a spustí se až Enterem (pracovní složka = kořen projektu).
	function uklidit(s) {
		if (vybrany && s.command) otevritKonzoliProjektu(vybrany, s.command, true);
	}
</script>

{#if projekty.chyba}
	<p class="empty">Projekty nejde najít: {projekty.chyba}</p>
{:else}
	<div class="cols">
		<ul class="list" use:posuvne={{ vyber: '.row.active', druh: 'radek' }}>
			<li class="list-filtr">
				<div class="mini-seg" use:posuvne role="radiogroup" aria-label="Filtr projektů">
					{#each REZIMY as r (r.id)}
						<button
							role="radio"
							aria-checked={projekty.rezim === r.id}
							class:on={projekty.rezim === r.id}
							onclick={() => (projekty.rezim = r.id)}
						>
							{r.label}{#if poctyRezimu[r.id]}<i>{poctyRezimu[r.id]}</i>{/if}
						</button>
					{/each}
				</div>
			</li>
			{#if projekty.dto?.projects.some((p) => p.git)}
				<li>
					<button
						class="row"
						class:active={prehledOtevren}
						onclick={() => (projekty.vybrany = PREHLED_GITU)}
					>
						<span class="p-ico"><GitCompare size={18} /></span>
						<span class="row-main">
							<span class="row-title">Přehled gitu</span>
							<span class="row-pub">neodeslané commity, změny a větve ve všech repozitářích</span>
						</span>
					</button>
				</li>
			{/if}
			{#if !skupiny.length}
				<li class="empty-row label-tech">
					{#if !projekty.dto}
						hledám projekty v indexu souborů…
					{:else if projekty.rezim !== 'vse' && projekty.dto.projects.length}
						filtru „{REZIMY.find((r) => r.id === projekty.rezim)?.label}" nic neodpovídá
					{:else if projekty.filter.trim() && projekty.dto.projects.length}
						hledání „{projekty.filter.trim()}" nic nenašlo
					{:else}
						žádný projekt jsem nenašel
					{/if}
				</li>
			{/if}
			{#each skupiny as g (g.id)}
				<li class="grp-head label-tech">{g.label} · {g.items.length}</li>
				{#each g.items as p (p.id)}
					<li>
						<button
							class="row"
							class:active={projekty.vybrany === p.id}
							onclick={() => (projekty.vybrany = p.id)}
							oncontextmenu={(e) => menuProjektu(e, p)}
						>
							<span class="p-ico">
								{#if p.git}<FolderGit2 size={18} />{:else}<Folder size={18} />{/if}
							</span>
							<span class="row-main">
								<span class="row-title">{p.name}</span>
								<span class="row-pub p-path">{p.path}</span>
								{#if p.stacks.length}
									<span class="p-stacks">
										{#each p.stacks as s (s)}
											<span class="stack" title={STACKY[s]?.label ?? s}>
												<DevIkona toolId={STACKY[s]?.tool ?? ''} symbol={symbolSady(s)} size={12} />
												{STACKY[s]?.label ?? s}
											</span>
										{/each}
									</span>
								{/if}
							</span>
							{#if p.git}
								<span class="p-git" title={p.git.error ?? zmenyText(p.git) ?? ''}>
									{#if p.git.error}
										<span class="p-err">!</span>
									{:else}
										<span class="mono p-br">{vetev(p.git)}</span>
										{#if p.git.dirty}
											<span class="dirty-dot" title="Neuložené změny: {zmenyText(p.git)}"></span>
										{/if}
									{/if}
								</span>
							{/if}
						</button>
					</li>
				{/each}
			{/each}
		</ul>

		<section class="detail">
			<div class="d-horni">
				{#if prehledOtevren}
					<div class="d-head">
						<span class="p-ico big"><GitCompare size={28} /></span>
						<div class="d-title">
							<h2>Přehled gitu</h2>
							<span class="d-meta">
								jen čtení · napřed/pozadu je vůči poslednímu fetch, WinSent nic nestahuje
							</span>
						</div>
						<button
							class="refresh"
							disabled={gitPrehled.nacita}
							title="Znovu přečíst větve všech repozitářů"
							onclick={() => nacistGitPrehled(true)}
						>
							{#if gitPrehled.nacita}<LoaderCircle size={15} class="spin" />{:else}<RefreshCw size={15} />{/if}
						</button>
					</div>
					{#if gitPrehled.chyba}
						<p class="p-warn">{gitPrehled.chyba}</p>
					{/if}
					{#if !gitPrehled.dto}
						<p class="p-load">čtu větve repozitářů…</p>
					{:else}
						<div class="pg-sum">
							<span class:hot={prehledSouhrn.napred}><b class="mono">{prehledSouhrn.napred}</b> s neodeslanými commity</span>
							<span class:hot={prehledSouhrn.zmeny}><b class="mono">{prehledSouhrn.zmeny}</b> s neuloženými změnami</span>
							<span><b class="mono">{prehledSouhrn.bezUpstreamu}</b> s větví bez upstreamu</span>
						</div>
						<DevSekce id="projekty:prehled" title="Repozitáře" count={prehledRepa.length}>
						<ul class="pg-list">
							{#each prehledRepa as r (r.id)}
								<li class="pg-repo">
									<button class="pg-name m-link" onclick={() => otevritProjekt(r.id)} title={r.path}>
										<FolderGit2 size={14} />
										{r.name}
									</button>
									{#if r.status?.dirty}
										<span class="cnt" style:--c="var(--warn)">{zmenyText(r.status)}</span>
									{/if}
									{#if r.error}
										<span class="p-warn">{r.error}</span>
									{/if}
									<span class="pg-branches">
										{#each r.branches.slice(0, 8) as b (b.name)}
											<span
												class="pg-br mono"
												class:head={b.head}
												title="{b.name}{b.upstream ? ` → ${b.upstream}` : ' — bez upstreamu'} · {fmtDatum(b.ts)}"
											>
												{b.name}
												<span class="faint">{fmtPred(b.ts)}</span>
												{#if b.ahead}<span class="hot">↑{b.ahead}</span>{/if}
												{#if b.behind}<span class="faint">↓{b.behind}</span>{/if}
												{#if b.gone}<span class="hot">upstream zmizel</span>{:else if !b.upstream}<span class="faint">bez upstreamu</span>{/if}
											</span>
										{/each}
										{#if r.branches.length > 8}<span class="faint">+{r.branches.length - 8}</span>{/if}
									</span>
								</li>
							{/each}
						</ul>
						</DevSekce>
					{/if}
				{:else if !vybrany}
					<div class="d-none-sel">
						<FolderSearch size={30} />
						{#if projekty.dto && !projekty.dto.projects.length}
							<p>
								V indexu souborů jsem nenašel žádný projekt (Cargo.toml, package.json, pom.xml,
								.git…).
							</p>
						{:else}
							<p>Vyber projekt vlevo — uvidíš stav gitu, soubory a historii.</p>
						{/if}
						{#if projekty.dto?.notes?.length}
							{#each projekty.dto.notes as n, i (i)}
								<p class="note">{n}</p>
							{/each}
						{/if}
					</div>
				{:else}
					<div class="d-head">
						<span class="p-ico big">
							{#if vybrany.git}<FolderGit2 size={28} />{:else}<Folder size={28} />{/if}
						</span>
						<div class="d-title">
							<h2 oncontextmenu={(e) => menuProjektu(e, vybrany)}>{vybrany.name}</h2>
							<button class="d-meta m-link mono p-dpath" title="Otevřít v Průzkumníku" onclick={() => otevrit(vybrany.path)}>
								{vybrany.path}
							</button>
						</div>
							<div class="p-akce">
								<span class="akce-sk">
									<button class="akce" class:spojene={akce?.ides?.length} title={ideTitulek} onclick={() => otevritV('ide', akce?.ide?.id ?? null)}>
										<CodeXml size={14} /> IDE
									</button>
									{#if akce?.ides?.length}
										<button class="akce sipka" title="Otevřít v jiném IDE" aria-label="Otevřít v jiném IDE" onclick={menuIde}>
											<ChevronDown size={13} />
										</button>
									{/if}
								</span>
								<button
									class="akce"
									title={akce?.terminal === 'wt' ? 'Otevřít Windows Terminal ve složce projektu' : 'Otevřít příkazový řádek ve složce projektu'}
									onclick={() => otevritV('terminal')}
								>
									<SquareTerminal size={14} /> Terminál
								</button>
								<button class="akce" title="Otevřít složku projektu v Průzkumníku" onclick={() => otevritV('folder')}>
									<FolderOpen size={14} /> Složka
								</button>
								{#if akce?.remote}
									<button class="akce" title="Otevřít {akce.remote} v prohlížeči" onclick={() => otevritV('remote')}>
										<ExternalLink size={14} /> Web
									</button>
								{/if}
								<button class="akce icon" title="Kopírovat cestu" aria-label="Kopírovat cestu" onclick={kopirovatCestu}>
									<Copy size={14} />
								</button>
								{#if vybrany.git}
									<button
										class="refresh"
										disabled={nacitaTenhle}
										title="Znovu přečíst stav gitu (jen čtení, nic se nestahuje)"
										onclick={() => nacistDetail(vybrany.id, true)}
									>
										{#if nacitaTenhle}<LoaderCircle size={15} class="spin" />{:else}<RefreshCw size={15} />{/if}
									</button>
								{/if}
							</div>
						</div>
						{#if chybaAkce}
							<p class="p-warn">{chybaAkce}</p>
						{/if}
					{#if vybrany.stacks.length}
						<div class="p-stacks big">
							{#each vybrany.stacks as s (s)}
								<span class="stack">
									<DevIkona toolId={STACKY[s]?.tool ?? ''} symbol={symbolSady(s)} size={14} />
									{STACKY[s]?.label ?? s}
								</span>
							{/each}
						</div>
					{/if}

					{#if projekty.chybaDetailu && !detail}
						<p class="p-warn">{projekty.chybaDetailu}</p>
					{/if}

					{#if vybrany.git}
						<DevSekce id="projekty:git" title="Git" sub={detail?.git ? vetev(detail.git.status) : ''}>
						{#if !detail}
							<p class="p-load">čtu stav repozitáře…</p>
						{:else if detail.git}
							{@const g = detail.git}
							{@const s = g.status}
							{#if s.error}
								<p class="p-warn">{s.error}</p>
							{:else}
								<dl class="facts">
									<dt>Větev</dt>
									<dd>
										<span class="mono"><GitBranch size={13} /> {vetev(s) || '—'}</span>
									</dd>
									<dt>Upstream</dt>
									<dd>
										{#if s.upstream}
											<span class="mono">{s.upstream}</span>
											{#if s.ahead != null}
												<span
													class="ab"
													title="Vůči stavu z posledního fetch — WinSent nic nestahuje"
												>
													<span class:hot={s.ahead}>↑{s.ahead}</span>
													<span class:hot={s.behind}>↓{s.behind}</span>
												</span>
											{/if}
										{:else}
											<span class="faint">nenastavený</span>
										{/if}
									</dd>
									<dt>Pracovní složka</dt>
									<dd class="counts">
										{#if !s.dirty}
											<span class="ok">čistá — nic neuloženého</span>
										{:else}
											{#if s.staged}<span class="cnt" style:--c="var(--ok)">{s.staged} připraveno</span>{/if}
											{#if s.modified}<span class="cnt" style:--c="var(--warn)">{s.modified} změněno</span>{/if}
											{#if s.untracked}<span class="cnt" style:--c="var(--net-down)">{s.untracked} nesledováno</span>{/if}
											{#if s.conflicts}<span class="cnt" style:--c="var(--danger)">{pocet(s.conflicts, 'konflikt', 'konflikty', 'konfliktů')}</span>{/if}
										{/if}
									</dd>
									<dt>Poslední commit</dt>
									<dd>
										{#if g.last_commit}
											<span class="lc-subj">{g.last_commit.subject}</span>
											<span class="faint" title={fmtDatum(g.last_commit.ts)}>
												{g.last_commit.author} · {fmtPred(g.last_commit.ts)} ·
												<span class="mono">{g.last_commit.short}</span>
											</span>
										{:else}
											<span class="faint">zatím žádný commit</span>
										{/if}
									</dd>
									<dt>Vzdálené</dt>
									<dd>
										{#if g.remotes.length}
											<ul class="remotes">
												{#each g.remotes as r (r.name)}
													<li
														oncontextmenu={(e) =>
															openMenu(e, {
																title: r.name,
																subtitle: r.url,
																hledat: [r.url],
																items: [akceKopirovat(r.url, 'Kopírovat adresu')]
															})}
													>
														<span class="r-name">{r.name}</span>
														<span class="mono r-url">{r.url}</span>
													</li>
												{/each}
											</ul>
										{:else}
											<span class="faint">žádné — jen místní repozitář</span>
										{/if}
									</dd>
								</dl>
							{/if}
						{/if}
						</DevSekce>
					{/if}

					<!-- Programy, které z projektu právě běží (ze seznamu procesů služby). -->
					{#snippet akceProcesu()}
						<button
							class="refresh mini"
							disabled={proc?.nacita}
							title="Znovu projít běžící programy"
							onclick={() => nacistProcesy(vybrany.id)}
						>
							{#if proc?.nacita}<LoaderCircle size={12} class="md-spin" />{:else}<RefreshCw size={12} />{/if}
						</button>
					{/snippet}
					<DevSekce id="projekty:procesy" title="Běží" count={proc?.list?.length ?? null} akce={akceProcesu}>
						{#if proc?.chyba}
							<p class="p-warn">{proc.chyba}</p>
						{:else if !proc?.list}
							<p class="p-load">procházím běžící programy…</p>
						{:else if !proc.list.length}
							<p class="p-load">Z projektu teď nic neběží.</p>
						{:else}
							<ul class="pr-list">
								{#each proc.list as p (p.pid)}
									<li>
										<button class="pr-row" title="Ukázat v Procesech" onclick={() => doProcesu(p)} oncontextmenu={(e) => menuProcesu(e, p)}>
											<!-- Ikona procesu (node.exe, cargo.exe…) od hostitele;
											     bez ní ikona aktivity jako dřív, nikdy prázdno. -->
											<AppIcon
												name={p.name}
												size={14}
												exe={p.name}
												klic={p.identity_key}
												pid={p.pid}
												zaloha
												typ="aktivita"
											/>
											<span class="pr-name">{p.name}</span>
											<span class="mono pr-pid">{p.pid}</span>
											<span class="pr-why" title={p.detail ?? ''}>
												{DUVOD[p.why] ?? p.why}{#if p.detail}<span class="mono"> · {p.detail}</span>{/if}
											</span>
											<span class="mono pr-mem">{fmtVelikost(p.ws_bytes)}</span>
										</button>
									</li>
								{/each}
							</ul>
						{/if}
					</DevSekce>

					<!-- Moduly: deklarované závislosti a nainstalované verze. -->
					{#snippet akceModulu()}
						<button
							class="refresh mini"
							disabled={modNacita}
							title="Znovu přečíst manifesty a nainstalované verze (jen čtení souborů)"
							onclick={() => nacistModuly(vybrany.id, true)}
						>
							{#if modNacita}<LoaderCircle size={12} class="md-spin" />{:else}<RefreshCw size={12} />{/if}
						</button>
					{/snippet}
					<DevSekce
						id="projekty:moduly"
						title="Moduly"
						sub={mod?.manifests.length ? pocet(mod.manifests.length, 'manifest', 'manifesty', 'manifestů') : ''}
						akce={akceModulu}
					>
					{#if !mod}
						<p class={moduly.chyba && !modNacita ? 'p-warn' : 'p-load'}>
							{modNacita ? 'čtu manifesty projektu…' : moduly.chyba}
						</p>
					{:else if !mod.manifests.length}
						<p class="p-load">
							Žádné závislosti v souborech, kterým rozumím (package.json, Cargo.toml, requirements.txt,
							pyproject.toml, pom.xml, build.gradle).
						</p>
					{:else}
						<div class="mods">
							{#each mod.manifests as m (m.path)}
								{@const n = problemu(m)}
								<details class="mod" open={mod.manifests.length <= 3}>
									<summary>
										<DevIkona toolId={ikonaManifestu(m)} symbol={symbolSady(m.manager ?? m.kind)} size={14} />
										<span class="mono md-path">{m.path}</span>
										{#if m.name}<span class="md-name">{m.name}</span>{/if}
										<span class="md-mgr" title={m.lockfile ? `zámek ${m.lockfile}` : 'bez zámku'}>
											{m.manager ?? DRUH_MANIFESTU[m.kind]}{#if m.lockfile}&nbsp;· {m.lockfile.split('/').pop()}{/if}
										</span>
										{#if n}
											<span class="md-warn" title="Nenainstalované nebo s jinou verzí, než požaduje manifest">{n}</span>
										{/if}
										<span class="md-cnt mono">{m.deps.length}</span>
									</summary>
									{#each m.notes as t, i (i)}
										<p class="md-note">{t}</p>
									{/each}
									<table class="md-tab">
										<thead>
											<tr><th>Název</th><th>Deklarováno</th><th>Nainstalováno</th></tr>
										</thead>
										<tbody>
											{#each m.deps as d, i (`${d.section}\u0000${d.name}\u0000${i}`)}
												{@const st = STAV_MODULU[d.status] ?? STAV_MODULU.unknown}
												<tr title={d.note ?? ''}>
													<td class="md-n">
														{#if symbolBalicku(d.name, m.manager ?? m.kind)}<SymIkona src={symbolBalicku(d.name, m.manager ?? m.kind)} size={13} mezera />{:else}<ZalozniIkona jmeno="balik" size={13} mezera />{/if}{d.name}
														{#if SEKCE[d.section]}<span class="md-sec">{SEKCE[d.section]}</span>{/if}
													</td>
													<td class="mono">{d.wanted ?? '—'}</td>
													<td class="mono md-inst {st.c}">
														{d.installed ?? ''}
														{#if st.text}<span class="md-st">{st.text}</span>{/if}
													</td>
												</tr>
											{/each}
										</tbody>
									</table>
								</details>
							{/each}
						</div>
						{#if mod.truncated}
							<p class="legend">velký projekt — prošla se jen část složek (strop počtu složek a manifestů)</p>
						{/if}
					{/if}
					</DevSekce>

					<!-- Zdraví: všechno jen na kliknutí; audit a outdated jdou na internet. -->
					<DevSekce id="projekty:zdravi" title="Zdraví">
					<div class="zd-akce">
						<button
							class="zd-btn"
							disabled={bezi('audit')}
							title="npm / pnpm audit a cargo audit — jde na internet, nic neinstaluje ani neopravuje"
							onclick={() => zdraviProjektu(vybrany.id, 'audit')}
						>
							{#if bezi('audit')}<LoaderCircle size={14} class="md-spin" />{:else}<ShieldAlert size={14} />{/if}
							Zranitelnosti
						</button>
						<button
							class="zd-btn"
							disabled={bezi('outdated')}
							title="npm / pnpm outdated, pip ve virtuálním prostředí projektu — jde na internet, nic neinstaluje"
							onclick={() => zdraviProjektu(vybrany.id, 'outdated')}
						>
							{#if bezi('outdated')}<LoaderCircle size={14} class="md-spin" />{:else}<PackageSearch size={14} />{/if}
							Zastaralé balíčky
						</button>
						<button
							class="zd-btn"
							disabled={bezi('sizes')}
							title="Spočítá velikost node_modules, target a .venv (jen čtení disku)"
							onclick={() => zdraviProjektu(vybrany.id, 'sizes')}
						>
							{#if bezi('sizes')}<LoaderCircle size={14} class="md-spin" />{:else}<HardDrive size={14} />{/if}
							Velikost závislostí
						</button>
					</div>

					{#each ['audit', 'outdated', 'sizes'] as co (co)}
						{#if zdrChyby[co]}<p class="p-warn">{zdrChyby[co]}</p>{/if}
					{/each}

					{#if zdr.audit}
						<div class="zd-blok">
							<h4 class="zd-h">Zranitelnosti</h4>
							{#if !zdr.audit.length}
								<p class="p-load">Nic ke kontrole — projekt nemá zámek npm/pnpm ani Cargo.lock.</p>
							{/if}
							{#each zdr.audit as b, i (`${b.manifest}\u0000${i}`)}
								<div class="zd-sub">
									<span class="mono md-path">{b.manifest || '—'}</span>
									<span class="md-mgr">{b.tool}</span>
									{#if b.counts}
										{#if b.counts.total}
											{#each ['critical', 'high', 'moderate', 'low'] as s (s)}
												{#if b.counts[s]}<span class="sev {s}">{b.counts[s]} {ZAVAZNOST[s]}</span>{/if}
											{/each}
										{:else}
											<span class="zd-ok">bez známých zranitelností</span>
										{/if}
									{/if}
								</div>
								{#if b.error}<p class="p-warn">{b.error}</p>{/if}
								{#if b.note}<p class="md-note">{b.note}</p>{/if}
								{#if b.items.length}
									<table class="md-tab zd-tab">
										<tbody>
											{#each b.items.slice(0, 60) as z, j (`${z.package}\u0000${z.id ?? ''}\u0000${j}`)}
												<tr title={z.id ?? ''}>
													<td class="md-n">
														{#if symbolBalicku(z.package) ?? symbolSouboru(b.manifest)}<SymIkona src={symbolBalicku(z.package) ?? symbolSouboru(b.manifest)} size={13} mezera />{:else}<ZalozniIkona jmeno="balik" size={13} mezera />{/if}{z.package}{#if z.direct}<span class="md-sec">přímá</span>{/if}
													</td>
													<td><span class="sev {z.severity}">{ZAVAZNOST[z.severity] ?? z.severity}</span></td>
													<td class="zd-title">{z.title}</td>
													<td class="mono">{z.fix ?? ''}</td>
												</tr>
											{/each}
										</tbody>
									</table>
									{#if b.items.length > 60}<p class="legend">a dalších {b.items.length - 60}</p>{/if}
								{/if}
							{/each}
						</div>
					{/if}

					{#if zdr.outdated}
						<div class="zd-blok">
							<h4 class="zd-h">Zastaralé balíčky</h4>
							{#if !zdr.outdated.length}
								<p class="p-load">Nic ke kontrole — projekt nemá závislosti npm ani virtuální prostředí Pythonu.</p>
							{/if}
							{#each zdr.outdated as b, i (`${b.manifest}\u0000${i}`)}
								<div class="zd-sub">
									<span class="mono md-path">{b.manifest}</span>
									<span class="md-mgr">{b.tool}</span>
									{#if !b.error && !b.note}
										{#if b.items.length}
											<span class="md-warn">{b.items.length}</span>
										{:else}
											<span class="zd-ok">všechno aktuální</span>
										{/if}
									{/if}
								</div>
								{#if b.error}<p class="p-warn">{b.error}</p>{/if}
								{#if b.note}<p class="md-note">{b.note}</p>{/if}
								{#if b.items.length}
									<table class="md-tab">
										<thead>
											<tr><th>Název</th><th>Nainstalováno</th><th>Podle rozsahu</th><th>Nejnovější</th></tr>
										</thead>
										<tbody>
											{#each b.items as z, j (`${z.name}\u0000${j}`)}
												<tr>
													<td class="md-n">
														{#if symbolBalicku(z.name) ?? symbolSouboru(b.manifest)}<SymIkona src={symbolBalicku(z.name) ?? symbolSouboru(b.manifest)} size={13} mezera />{:else}<ZalozniIkona jmeno="balik" size={13} mezera />{/if}{z.name}
													</td>
													<td class="mono">{z.current ?? '—'}</td>
													<td class="mono">{z.wanted ?? '—'}</td>
													<td class="mono md-inst warn">{z.latest ?? '—'}</td>
												</tr>
											{/each}
										</tbody>
									</table>
								{/if}
							{/each}
						</div>
					{/if}

					{#if zdr.sizes}
						<div class="zd-blok">
							<h4 class="zd-h">Velikost závislostí a sestavení</h4>
							{#if !zdr.sizes.length}
								<p class="p-load">Projekt nemá node_modules, target ani virtuální prostředí.</p>
							{:else}
								<ul class="zd-vel">
									{#each zdr.sizes as s (s.path)}
										<li>
											<HardDrive size={14} />
											<span class="zd-vm">
												<span class="mono md-path">{s.path}</span>
												<span class="md-note">{SLOZKA[s.kind] ?? s.kind}</span>
											</span>
											<span class="zd-vs mono">
												{s.truncated ? 'víc než ' : ''}{fmtVelikost(s.bytes)}
												<span class="md-note">{s.files.toLocaleString('cs-CZ')} souborů</span>
											</span>
											{#if s.command}
												<button
													class="zd-btn"
													title="Otevře konzoli projektu s příkazem „{s.command}“ — spustí se až Enterem"
													onclick={() => uklidit(s)}
												>
													<Eraser size={14} /> Uklidit…
												</button>
											{/if}
										</li>
									{/each}
								</ul>
								<p class="legend">
									úklid smaže jen stažené závislosti nebo výstup sestavení — příští sestavení nebo
									instalace je stáhne či vytvoří znovu
								</p>
							{/if}
						</div>
					{/if}
					</DevSekce>

					{#if detail || !vybrany.git}
						<DevSekce id="projekty:soubory" title="Soubory" sub="klik na soubor ho otevře v IDE">
						<div class="box tree-box">
							{#key `${vybrany.id}:${detail?.loaded_ts ?? 0}`}
								<DevStrom projektId={vybrany.id} />
							{/key}
						</div>
						{#if vybrany.git}
							<p class="legend">
								{#each Object.keys(STAV_POPIS) as k (k)}
									<span class="lg"><b style:color={STAV_BARVA[k]}>{k}</b> {STAV_POPIS[k]}</span>
								{/each}
								<span class="lg">· tečka u složky = změna uvnitř</span>
							</p>
						{/if}
						</DevSekce>
					{/if}

					{#if detail?.git && !detail.git.status.error}
						{@const g = detail.git}
						<DevSekce
							id="projekty:historie"
							title="Historie"
							sub="posledních {g.graph.filter((r) => r.hash).length} commitů ze všech větví"
						>
						{#if g.log_error}
							<p class="p-warn">{g.log_error}</p>
						{:else if !g.graph.length}
							<p class="p-load">repozitář zatím nemá žádný commit</p>
						{:else}
							<div class="box graf-box">
								<DevGitGraf rows={g.graph} lanes={g.lanes} head={g.status.oid} zmeny={zmenyText(g.status)} />
							</div>
						{/if}
						</DevSekce>
					{/if}
								{/if}
							</div>
							{#if konzoleP && !prehledOtevren}
								{#key konzoleP.klic}
									<DevConsole k={konzoleP} />
								{/key}
							{/if}
						</section>
					</div>
				{/if}

				<style>
					.akce-sk {
						display: inline-flex;
					}
					.akce.spojene {
						border-top-right-radius: 0;
						border-bottom-right-radius: 0;
					}
					.akce.sipka {
						border-top-left-radius: 0;
						border-bottom-left-radius: 0;
						border-left: none;
						padding-left: 4px;
						padding-right: 4px;
					}
					.pr-list {
						list-style: none;
						margin: 0;
						padding: 0;
					}
					.pr-row {
						width: 100%;
						display: flex;
						align-items: center;
						gap: 8px;
						padding: 5px 6px;
						background: none;
						border: none;
						border-radius: var(--radius-sm);
						color: var(--text-dim);
						font: inherit;
						font-size: var(--fs-sm);
						text-align: left;
						cursor: pointer;
					}
					.pr-row:hover {
						background: var(--surface-hover);
						color: var(--text);
					}
					.pr-name {
						color: var(--text);
						white-space: nowrap;
					}
					.pr-pid,
					.pr-mem {
						color: var(--text-faint);
						font-size: var(--fs-xs);
						flex: none;
					}
					.pr-why {
						flex: 1;
						min-width: 0;
						overflow: hidden;
						text-overflow: ellipsis;
						white-space: nowrap;
						color: var(--text-faint);
						font-size: var(--fs-xs);
					}
					.p-akce {
						display: flex;
						align-items: center;
						gap: 6px;
						flex: none;
					}
					.akce {
						display: inline-flex;
						align-items: center;
						gap: 5px;
						background: none;
						border: 1px solid var(--border);
						border-radius: var(--radius-sm);
						color: var(--text-dim);
						font: inherit;
						font-size: var(--fs-sm);
						padding: 4px 9px;
						cursor: pointer;
						white-space: nowrap;
					}
					.akce.icon {
						padding: 4px 6px;
					}
					.akce:hover {
						color: var(--text);
						border-color: var(--border-strong);
					}
					.pg-sum {
						display: flex;
						gap: 14px;
						flex-wrap: wrap;
						margin: 0 0 12px;
						font-size: var(--fs-sm);
						color: var(--text-faint);
					}
					.pg-sum b {
						color: var(--text-dim);
						font-size: var(--fs-md);
					}
					.pg-sum .hot b {
						color: var(--warn);
					}
					.pg-list {
						list-style: none;
						margin: 0;
						padding: 0;
						display: flex;
						flex-direction: column;
						gap: 6px;
					}
					.pg-repo {
						display: flex;
						flex-wrap: wrap;
						align-items: center;
						gap: 4px 10px;
						padding: 7px 10px;
						border: 1px solid var(--border);
						border-radius: var(--radius-sm);
						background: var(--panel);
					}
					.pg-name {
						display: inline-flex;
						align-items: center;
						gap: 6px;
						color: var(--text) !important;
						font: inherit;
						font-size: var(--fs-md);
					}
					.pg-branches {
						display: flex;
						flex-wrap: wrap;
						gap: 4px 6px;
						width: 100%;
					}
					.pg-br {
						display: inline-flex;
						gap: 5px;
						align-items: baseline;
						font-size: var(--fs-2xs);
						color: var(--text-dim);
						border: 1px solid var(--border);
						border-radius: 999px;
						padding: 1px 8px;
					}
					.pg-br.head {
						border-color: color-mix(in srgb, var(--accent) 55%, transparent);
						color: var(--text);
					}
					.pg-br .hot {
						color: var(--warn);
					}
	.p-ico {
		color: var(--text-dim);
		display: inline-grid;
		place-items: center;
		flex: none;
	}
	.p-ico.big {
		color: var(--text);
	}
	.p-path {
		direction: rtl;
		text-align: left;
	}
	.p-stacks {
		display: flex;
		flex-wrap: wrap;
		gap: 4px;
		margin-top: 3px;
	}
	.p-stacks.big {
		margin: -6px 0 14px;
	}
	.stack {
		display: inline-flex;
		align-items: center;
		gap: 4px;
		font-size: var(--fs-3xs);
		color: var(--text-dim);
		border: 1px solid var(--border);
		border-radius: 999px;
		padding: 1px 7px 1px 3px;
		background: var(--surface);
		white-space: nowrap;
	}
	.p-stacks.big .stack {
		font-size: var(--fs-xs);
		padding: 2px 9px 2px 4px;
	}
	.p-git {
		display: flex;
		align-items: center;
		gap: 6px;
		flex: none;
		max-width: 120px;
	}
	.p-br {
		font-size: var(--fs-2xs);
		color: var(--text-faint);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.p-err {
		color: var(--warn);
		font-weight: 700;
	}
	.dirty-dot {
		width: 7px;
		height: 7px;
		border-radius: 50%;
		background: var(--warn);
		box-shadow: var(--glow-warn);
		flex: none;
	}
	.p-dpath {
		display: block;
		max-width: 100%;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		direction: rtl;
		text-align: left;
		font-size: var(--fs-sm);
	}
	.note {
		font-size: var(--fs-xs) !important;
		color: var(--text-faint);
	}
	.p-warn {
		margin: 4px 0 10px;
		font-size: var(--fs-sm);
		color: var(--warn);
	}
	.p-load {
		margin: 4px 0 10px;
		font-size: var(--fs-sm);
		color: var(--text-faint);
	}
	.facts {
		display: grid;
		grid-template-columns: max-content 1fr;
		gap: 6px 16px;
		margin: 0;
		font-size: var(--fs-md);
	}
	.facts dt {
		color: var(--text-faint);
		font-size: var(--fs-sm);
	}
	.facts dd {
		margin: 0;
		min-width: 0;
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 4px 10px;
	}
	.facts dd .mono {
		display: inline-flex;
		align-items: center;
		gap: 5px;
	}
	.faint {
		color: var(--text-faint);
		font-size: var(--fs-sm);
	}
	.ok {
		color: var(--ok);
		font-size: var(--fs-sm);
	}
	.ab {
		font-family: var(--font-mono);
		font-size: var(--fs-xs);
		color: var(--text-faint);
		display: inline-flex;
		gap: 6px;
	}
	.ab .hot {
		color: var(--warn);
	}
	.cnt {
		font-size: var(--fs-xs);
		color: var(--c);
		border: 1px solid color-mix(in srgb, var(--c) 40%, transparent);
		border-radius: 999px;
		padding: 1px 8px;
	}
	.lc-subj {
		color: var(--text);
	}
	.remotes {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 2px;
		min-width: 0;
		width: 100%;
	}
	.remotes li {
		display: flex;
		gap: 10px;
		min-width: 0;
	}
	.r-name {
		color: var(--text-dim);
		font-size: var(--fs-sm);
		flex: none;
	}
	.r-url {
		font-size: var(--fs-sm);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.box {
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		background: var(--panel);
	}
	.tree-box {
		max-height: 340px;
		overflow-y: auto;
		padding: 4px 0;
	}
	.graf-box {
		padding: 4px 0 4px 2px;
		overflow: hidden;
	}
	.legend {
		display: flex;
		flex-wrap: wrap;
		gap: 4px 12px;
	}
	.lg b {
		font-family: var(--font-mono);
	}

	/* ── Moduly a zdraví ── */
	.refresh.mini {
		padding: 2px 4px;
	}
	/* Načítání = jiná ikona (kroužek), ne roztočená původní. */
	:global(.md-spin) {
		animation: md-spin 1s linear infinite;
	}
	@keyframes -global-md-spin {
		to {
			transform: rotate(360deg);
		}
	}
	.mods {
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	.mod {
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		background: var(--panel);
	}
	/* Nativní <details>: kde to prohlížeč neumí, otevře se hned. */
	@media (prefers-reduced-motion: no-preference) {
		.mod {
			interpolate-size: allow-keywords;
		}
		.mod::details-content {
			height: 0;
			overflow: clip;
			transition:
				height 0.2s cubic-bezier(0.33, 1, 0.68, 1),
				content-visibility 0.2s allow-discrete;
		}
		.mod[open]::details-content {
			height: auto;
		}
	}
	.mod summary {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 5px 10px;
		cursor: pointer;
		font-size: var(--fs-sm);
		min-width: 0;
	}
	.mod summary:hover {
		background: var(--surface-hover);
	}
	.md-path {
		font-size: var(--fs-sm);
		color: var(--text);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		min-width: 0;
	}
	.md-name {
		color: var(--text-faint);
		font-size: var(--fs-xs);
		white-space: nowrap;
	}
	.md-mgr {
		font-size: var(--fs-2xs);
		text-transform: uppercase;
		letter-spacing: 0.06em;
		color: var(--text-dim);
		border: 1px solid var(--border-strong);
		border-radius: 999px;
		padding: 1px 7px;
		white-space: nowrap;
	}
	.md-cnt {
		margin-left: auto;
		font-size: var(--fs-2xs);
		color: var(--text-faint);
	}
	.md-warn {
		font-family: var(--font-mono);
		font-size: var(--fs-2xs);
		color: var(--warn);
		border: 1px solid color-mix(in srgb, var(--warn) 45%, transparent);
		border-radius: 999px;
		padding: 0 6px;
	}
	.md-note {
		margin: 2px 10px 4px;
		font-size: var(--fs-xs);
		color: var(--text-faint);
	}
	.zd-vm .md-note,
	.zd-vs .md-note {
		margin: 0;
	}
	.md-tab {
		width: 100%;
		border-collapse: collapse;
		table-layout: fixed;
		font-size: var(--fs-sm);
		margin-bottom: 4px;
	}
	.md-tab th {
		text-align: left;
		font-weight: 500;
		font-size: var(--fs-2xs);
		color: var(--text-faint);
		text-transform: uppercase;
		letter-spacing: 0.06em;
		padding: 3px 10px;
		border-bottom: 1px solid var(--border);
	}
	.md-tab td {
		padding: 3px 10px;
		border-top: 1px dashed var(--border);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		color: var(--text-dim);
	}
	.md-tab tr:hover td {
		background: var(--surface-hover);
	}
	.md-n {
		color: var(--text) !important;
	}
	.md-sec {
		margin-left: 6px;
		font-size: var(--fs-3xs);
		color: var(--text-faint);
		border: 1px solid var(--border);
		border-radius: 999px;
		padding: 0 5px;
	}
	.md-inst.warn {
		color: var(--warn);
	}
	.md-inst.faint {
		color: var(--text-faint);
	}
	.md-st {
		margin-left: 6px;
		font-family: var(--font-ui);
		font-size: var(--fs-2xs);
	}
	.zd-akce {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
		margin-bottom: 8px;
	}
	.zd-btn {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		background: var(--panel);
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		color: var(--text-dim);
		font: inherit;
		font-size: var(--fs-sm);
		padding: 4px 10px;
		cursor: pointer;
		white-space: nowrap;
	}
	.zd-btn:hover:not(:disabled) {
		color: var(--text);
		border-color: var(--border-strong);
	}
	.zd-btn:disabled {
		cursor: default;
		opacity: 0.7;
	}
	.zd-blok {
		margin: 6px 0 10px;
	}
	.zd-h {
		margin: 0 0 6px;
		font-size: var(--fs-sm);
		font-weight: 500;
		color: var(--text-dim);
	}
	.zd-sub {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 6px 8px;
		margin: 6px 0 4px;
	}
	.zd-ok {
		font-size: var(--fs-xs);
		color: var(--ok);
	}
	.zd-title {
		color: var(--text) !important;
	}
	.zd-tab td:nth-child(1) {
		width: 26%;
	}
	.zd-tab td:nth-child(2) {
		width: 13%;
	}
	.zd-tab td:nth-child(4) {
		width: 20%;
	}
	.sev {
		font-size: var(--fs-2xs);
		border-radius: 999px;
		padding: 0 7px;
		border: 1px solid var(--border-strong);
		color: var(--text-dim);
		white-space: nowrap;
	}
	.sev.critical,
	.sev.high {
		color: var(--danger);
		border-color: color-mix(in srgb, var(--danger) 45%, transparent);
	}
	.sev.moderate,
	.sev.warning {
		color: var(--warn);
		border-color: color-mix(in srgb, var(--warn) 45%, transparent);
	}
	.zd-vel {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	.zd-vel li {
		display: flex;
		align-items: center;
		gap: 10px;
		padding: 6px 10px;
		background: var(--panel);
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		color: var(--text-dim);
	}
	.zd-vm {
		display: flex;
		flex-direction: column;
		min-width: 0;
		flex: 1;
	}
	.zd-vs {
		display: flex;
		flex-direction: column;
		align-items: flex-end;
		font-size: var(--fs-md);
		color: var(--text);
		white-space: nowrap;
	}
</style>
