<script>
	// Dev tools: co z vývojářské výbavy v počítači je, v jaké verzi, kde
	// leží a kdo ho používá. Záložky nahoře: Nástroje (tady), Projekty,
	// Knihovny a Systémové knihovny (vlastní komponenty v lib/Dev*.svelte,
	// data v lib/devdata.svelte.js). Rozvržení všude jako Programs —
	// seznam vlevo, detail vpravo. Aktualizace nástroje se spouští
	// v konzoli v dolní polovině detailu, a to až na kliknutí.
	//
	// Nic tu neběží na pozadí: hledání nástrojů i kontrola verzí se
	// pouští jen při otevření stránky a na tlačítko, a hostitel výsledky
	// drží v mezipaměti (kontrolu hodinu). Žádné pravidelné dotazy.
	import { onMount, untrack } from 'svelte';
	import { invoke } from '@tauri-apps/api/core';
	import {
		RefreshCw,
		Search,
		Wrench,
		CloudDownload,
		CircleArrowUp,
		FolderGit2,
		Folder
	} from 'lucide-svelte';
	import DevIkona from '$lib/DevIkona.svelte';
	import DevConsole from '$lib/DevConsole.svelte';
	import DevProjekty from '$lib/DevProjekty.svelte';
	import DevKnihovny from '$lib/DevKnihovny.svelte';
	import DevSystem from '$lib/DevSystem.svelte';
	import {
		ZALOZKY,
		stranka,
		kdyzViditelne,
		ikonyZnovu,
		projekty,
		nacistProjekty,
		projektyNastroje,
		knihovny,
		nacistKnihovny,
		nacistVelikosti,
		systemove,
		nacistSystemove
	} from '$lib/devdata.svelte.js';
	import { openMenu, akceKopirovat, akceOtevritUmisteni, oddelovac } from '$lib/itemmenu.svelte.js';
	import { KATEGORIE, konzole, otevritKonzoli } from '$lib/devtools.svelte.js';

	let dto = $state.raw(null);
	let loadError = $state('');
	let skenuje = $state(false);
	let kontroluje = $state(false);
	let chybaKontroly = $state('');
	let filter = $state('');
	let selectedId = $state(null);

	// Výsledky kontroly verzí podle instalace. Nové hledání nástrojů
	// (Obnovit) je nemusí nést — kontrolu dělá jiný příkaz — a bez téhle
	// paměti by po každém Obnovit zhasly všechny „k aktualizaci".
	let aktualizace = $state.raw(new Map());
	const klic = (t, i) => `${t.id}\u0000${i.key}`;
	const upd = (t, i) => i.update ?? aktualizace.get(klic(t, i)) ?? null;

	// Pořadí požadavků. Obnovit a kontrola běží každý jinak dlouho
	// a oba vrací celý seznam; platí ten, který byl vyžádaný později,
	// ne ten, který dorazil později — jinak by pomalá kontrola přepsala
	// čerstvý sken starým stavem.
	let generace = 0;
	let pouzita = 0;

	function prevzit(d, gen) {
		const m = new Map(aktualizace);
		for (const t of d?.tools ?? []) {
			for (const i of t.installs ?? []) if (i.update) m.set(klic(t, i), i.update);
		}
		aktualizace = m;
		if (gen < pouzita) return;
		pouzita = gen;
		dto = d;
		loadError = '';
	}

	async function nacist(force) {
		const gen = ++generace;
		skenuje = true;
		try {
			prevzit(await invoke('query_devtools', { force }), gen);
			// Nová detekce může najít nástroj, který předtím ikonu neměl.
			if (force) ikonyZnovu();
		} catch (e) {
			// Seznam, který už je načtený, chyba neschová — jen se neobnoví.
			if (!dto) loadError = String(e);
		}
		skenuje = false;
	}

	// Vynucená kontrola, o kterou se požádalo, zatímco jiná běžela
	// (třeba po doběhnuté aktualizaci). Běžící kontrola může nést stav
	// z doby před aktualizací, takže se po ní pustí ještě jednou.
	let kontrolaZnovu = false;

	async function zkontrolovat(force) {
		if (kontroluje) {
			if (force) kontrolaZnovu = true;
			return;
		}
		const gen = ++generace;
		kontroluje = true;
		chybaKontroly = '';
		try {
			prevzit(await invoke('check_devtool_updates', { force }), gen);
		} catch (e) {
			chybaKontroly = String(e);
		}
		kontroluje = false;
		if (kontrolaZnovu) {
			kontrolaZnovu = false;
			zkontrolovat(true);
		}
	}

	// Seznam po kategoriích v pevném pořadí. Nástroj bez instalace se
	// nezobrazuje a kategorie bez nástrojů taky ne.
	let skupiny = $derived.by(() => {
		const f = filter.trim().toLowerCase();
		const tools = (dto?.tools ?? []).filter(
			(t) =>
				t.installs?.length &&
				(!f || t.name.toLowerCase().includes(f) || t.id.toLowerCase().includes(f))
		);
		const kat = [...KATEGORIE];
		for (const t of tools) {
			if (!kat.some((k) => k.id === t.category)) kat.push({ id: t.category, label: t.category });
		}
		return kat
			.map((k) => ({
				...k,
				items: tools
					.filter((t) => t.category === k.id)
					.toSorted((a, b) => a.name.localeCompare(b.name, 'cs'))
			}))
			.filter((g) => g.items.length);
	});

	let pocetNastroju = $derived((dto?.tools ?? []).filter((t) => t.installs?.length).length);

	let selected = $derived((dto?.tools ?? []).find((t) => t.id === selectedId) ?? null);

	/// Instalace, kterou spustí terminál (první na PATH); jinak první.
	const aktivni = (t) => t.installs.find((i) => i.active) ?? t.installs[0];
	const zastaraly = (t) => t.installs.some((i) => upd(t, i)?.outdated);

	let kAktualizaci = $derived(
		(dto?.tools ?? []).reduce((n, t) => n + t.installs.filter((i) => upd(t, i)?.outdated).length, 0)
	);

	const kategorie = (id) => KATEGORIE.find((k) => k.id === id)?.label ?? id;

	// Projekty, které vybraný nástroj používají („kde se používá").
	// Hledání projektů jde přes index služby a git status — spustí se
	// až s prvním otevřeným detailem nástroje, ne s otevřením stránky.
	$effect(() => {
		if (!selectedId) return;
		untrack(() => kdyzViditelne(() => nacistProjekty(false)));
	});
	let projektyVybraneho = $derived(selected ? projektyNastroje(selected.id) : []);

	function otevritProjekt(p) {
		projekty.vybrany = p.id;
		stranka.zalozka = 'projekty';
	}

	/// Obnovit v hlavičce: podle záložky.
	async function obnovitZalozku() {
		const z = stranka.zalozka;
		if (z === 'projekty') await nacistProjekty(true);
		else if (z === 'knihovny') {
			await nacistKnihovny(true);
			nacistVelikosti(true);
		} else if (z === 'system') await nacistSystemove(true);
	}

	let pocty = $derived({
		nastroje: dto ? pocetNastroju : null,
		projekty: projekty.dto?.projects?.length ?? null,
		knihovny: knihovny.dto?.managers?.length ?? null,
		system: null
	});

	function pocet(n, jeden, dva, pet) {
		return `${n} ${n === 1 ? jeden : n >= 2 && n <= 4 ? dva : pet}`;
	}

	/// „winget:Git.Git" → „winget · Git.Git" — správce a jeho id balíčku.
	function zdroj(s) {
		const i = s.indexOf(':');
		return i > 0 ? `${s.slice(0, i)} · ${s.slice(i + 1)}` : s;
	}

	function fmtCas(ts) {
		if (!ts) return '—';
		return new Date(ts * 1000).toLocaleTimeString('cs-CZ', { hour: '2-digit', minute: '2-digit' });
	}

	/// Stav aktualizace instalace jako štítek: text, třída a vysvětlivka.
	function stavAktualizace(t, i) {
		const u = upd(t, i);
		if (!u) {
			return kontroluje
				? { text: 'ověřuji…', c: 'wait', title: '' }
				: { text: 'neověřeno', c: '', title: 'Klikni na Zkontrolovat aktualizace' };
		}
		if (!u.latest) {
			return {
				text: 'nelze ověřit',
				c: '',
				title: u.note ?? 'Pro tenhle nástroj není odkud zjistit nejnovější verzi'
			};
		}
		if (u.outdated) return { text: `nová ${u.latest}`, c: 'warn', title: 'Je dostupná novější verze' };
		return { text: 'aktuální', c: 'ok', title: `Nejnovější verze je ${u.latest}` };
	}

	async function openPath(path) {
		try {
			await invoke('open_path', { path });
		} catch {
			/* cesta mezitím zmizela */
		}
	}

	function menuInstalace(e, t, i) {
		openMenu(e, {
			title: t.name,
			subtitle: i.version ?? '',
			hledat: [t.name],
			items: [
				akceOtevritUmisteni(i.path),
				oddelovac,
				akceKopirovat(i.path, 'Kopírovat cestu'),
				akceKopirovat(i.version, 'Kopírovat verzi')
			]
		});
	}

	function aktualizovat(t, i) {
		otevritKonzoli(t, i);
	}

	// Aktualizace v konzoli doběhla: přeskenovat a znovu ověřit verze.
	// Bez vynucené kontroly by mezipaměť hostitele ještě hodinu tvrdila
	// „k aktualizaci" u nástroje, který je už aktuální. Sleduje se
	// příznak z modulu konzole — doběhnout mohla i ve chvíli, kdy tahle
	// stránka nebyla otevřená.
	$effect(() => {
		if (!konzole.obnovit) return;
		konzole.obnovit = false;
		untrack(async () => {
			await nacist(true);
			await zkontrolovat(true);
		});
	});

	onMount(async () => {
		// Po návratu na stránku s otevřenou konzolí ukázat i nástroj,
		// ke kterému patří.
		if (konzole.cil) selectedId = konzole.cil.toolId;
		await nacist(false);
	});

	// Kontrola verzí jde na síť — jen když je vidět záložka Nástroje
	// (stránka si pamatuje poslední záložku, otevřít ji na Projektech
	// nemá nic stahovat). Hostitel výsledek drží hodinu, takže opakované
	// otevření stránky nic znovu nestahuje.
	let kontrolaSpustena = false;
	$effect(() => {
		if (stranka.zalozka !== 'nastroje' || !dto || kontrolaSpustena) return;
		kontrolaSpustena = true;
		untrack(() => kdyzViditelne(() => zkontrolovat(false)));
	});
</script>

<div class="page">
	<header class="head">
		<h1>Dev tools</h1>
		<div class="seg" role="tablist">
			{#each ZALOZKY as z (z.id)}
				<button
					role="tab"
					aria-selected={stranka.zalozka === z.id}
					class:active={stranka.zalozka === z.id}
					onclick={() => (stranka.zalozka = z.id)}
				>
					{z.label}
					{#if pocty[z.id] != null}<i>{pocty[z.id]}</i>{/if}
				</button>
			{/each}
		</div>
		{#if stranka.zalozka === 'nastroje'}
			{#if dto}
				<span class="sub">
					{pocet(pocetNastroju, 'nástroj', 'nástroje', 'nástrojů')} · sken {fmtCas(dto.scanned_ts)}
					{#if kAktualizaci}
						· <span class="sub-warn">{kAktualizaci} k aktualizaci</span>
					{/if}
				</span>
			{/if}
			<div class="filter">
				<Search size={14} />
				<input placeholder="hledat nástroj…" bind:value={filter} />
			</div>
			<button
				class="check-btn"
				class:spinning={kontroluje}
				onclick={() => zkontrolovat(true)}
				disabled={kontroluje || !dto}
				title="Zjistí nejnovější verze (jde na internet)"
			>
				<CloudDownload size={15} />
				{kontroluje ? 'ověřuji…' : 'Zkontrolovat aktualizace'}
			</button>
			<button
				class="refresh"
				class:spinning={skenuje}
				onclick={() => nacist(true)}
				disabled={skenuje}
				title={skenuje ? 'Hledám nástroje…' : 'Obnovit — znovu najít nástroje a jejich verze'}
			>
				<RefreshCw size={15} />
			</button>
		{:else if stranka.zalozka === 'projekty'}
			{#if projekty.dto}
				<span class="sub">
					sken {fmtCas(projekty.dto.scanned_ts)} · index {projekty.dto.volumes.join(' ') || '—'}
				</span>
			{/if}
			<div class="filter">
				<Search size={14} />
				<input placeholder="hledat projekt…" bind:value={projekty.filter} />
			</div>
			<button
				class="refresh"
				class:spinning={projekty.nacita}
				onclick={obnovitZalozku}
				disabled={projekty.nacita}
				title={projekty.nacita ? 'Hledám projekty…' : 'Obnovit — znovu najít projekty a přečíst stav gitu'}
			>
				<RefreshCw size={15} />
			</button>
		{:else if stranka.zalozka === 'knihovny'}
			{#if knihovny.dto}
				<span class="sub">sken {fmtCas(knihovny.dto.scanned_ts)}</span>
			{/if}
			<div class="filter">
				<Search size={14} />
				<input placeholder="hledat balíček…" bind:value={knihovny.filter} />
			</div>
			<button
				class="refresh"
				class:spinning={knihovny.nacita}
				onclick={obnovitZalozku}
				disabled={knihovny.nacita}
				title={knihovny.nacita ? 'Čtu seznamy…' : 'Obnovit — znovu přečíst seznamy a velikosti'}
			>
				<RefreshCw size={15} />
			</button>
		{:else}
			{#if systemove.dto}
				<span class="sub">systém {systemove.dto.native_arch} · sken {fmtCas(systemove.dto.scanned_ts)}</span>
			{/if}
			<button
				class="refresh push"
				class:spinning={systemove.nacita}
				onclick={obnovitZalozku}
				disabled={systemove.nacita}
				title="Obnovit — znovu přečíst registr a verze knihoven"
			>
				<RefreshCw size={15} />
			</button>
		{/if}
	</header>
	{#if stranka.zalozka === 'projekty'}
		<DevProjekty />
	{:else if stranka.zalozka === 'knihovny'}
		<DevKnihovny />
	{:else if stranka.zalozka === 'system'}
		<DevSystem />
	{:else}
	{#if chybaKontroly}
		<p class="check-err">Kontrolu aktualizací nejde dokončit: {chybaKontroly}</p>
	{/if}

	{#if loadError}
		<p class="empty">Nelze zjistit vývojářské nástroje: {loadError}</p>
	{:else}
		<div class="cols">
			<ul class="list">
				{#if !skupiny.length}
					<li class="empty-row label-tech">
						{#if !dto}
							hledám nástroje…
						{:else if filter.trim() && pocetNastroju}
							hledání „{filter.trim()}" nic nenašlo
						{:else}
							žádný vývojářský nástroj jsem nenašel
						{/if}
					</li>
				{/if}
				{#each skupiny as g (g.id)}
					<li class="grp-head label-tech">{g.label}</li>
					{#each g.items as t (t.id)}
						{@const a = aktivni(t)}
						<li>
							<button
								class="row"
								class:active={selectedId === t.id}
								onclick={() => (selectedId = t.id)}
								oncontextmenu={(e) => menuInstalace(e, t, a)}
							>
								<DevIkona toolId={t.id} kategorie={t.category} size={19} />
								<span class="row-main">
									<span class="row-title">{t.name}</span>
									<span class="row-pub">
										{t.installs.length > 1
											? pocet(t.installs.length, 'instalace', 'instalace', 'instalací')
											: (a.source ?? '')}
									</span>
								</span>
								{#if zastaraly(t)}
									<span class="upd-dot" title="Je dostupná novější verze"></span>
								{/if}
								<span class="row-ver mono">{a.version ?? '—'}</span>
							</button>
						</li>
					{/each}
				{/each}
			</ul>

			<section class="detail">
				<div class="d-horni">
					{#if !selected}
						<div class="d-none-sel">
							<Wrench size={30} />
							{#if dto && !pocetNastroju}
								<p>
									V počítači jsem nenašel žádný ze sledovaných nástrojů (Git, Node.js, Python, Java,
									Rust, .NET, C/C++…).
								</p>
							{:else}
								<p>Vyber nástroj vlevo — uvidíš jeho verze, umístění a kde se používá.</p>
							{/if}
						</div>
					{:else}
						{@const a = aktivni(selected)}
						<div class="d-head">
							<DevIkona toolId={selected.id} kategorie={selected.category} size={30} />
							<div class="d-title">
								<h2>{selected.name}</h2>
								<span class="d-meta">
									{kategorie(selected.category)} ·
									{pocet(selected.installs.length, 'instalace', 'instalace', 'instalací')}
									{#if a.version}· v terminálu {a.version}{/if}
								</span>
							</div>
						</div>

						<ul class="inst-list">
							{#each selected.installs as i (i.key)}
								{@const u = upd(selected, i)}
								{@const st = stavAktualizace(selected, i)}
								<li
									class="inst"
									class:act={i.active}
									oncontextmenu={(e) => menuInstalace(e, selected, i)}
								>
									<div class="i-top">
										<span class="i-ver mono">{i.version ?? 'verze nezjištěna'}</span>
										{#if i.active}
											<span
												class="i-badge ok"
												title="Tuhle instalaci spustí terminál — je na PATH první"
											>
												aktivní
											</span>
										{/if}
										{#if i.source}
											<span class="m-src" title="Kdo instalaci spravuje">{zdroj(i.source)}</span>
										{/if}
										<span class="i-upd {st.c}" title={st.title}>{st.text}</span>
										{#if u?.outdated}
											{#if u.command}
												<button
													class="upd-btn"
													disabled={konzole.bezi}
													title={konzole.bezi
														? 'V konzoli už běží jiný příkaz'
														: `Otevře konzoli s příkazem ${u.command}`}
													onclick={() => aktualizovat(selected, i)}
												>
													<CircleArrowUp size={15} /> Aktualizovat
												</button>
											{:else}
												<span class="i-own" title={u.note ?? ''}>
													aktualizuje ho jeho vlastní instalátor
												</span>
											{/if}
										{/if}
									</div>
									<button
										class="i-path mono m-link"
										title="Otevřít v Průzkumníku"
										onclick={() => openPath(i.path)}>{i.path}</button
									>
									{#if i.usage?.length}
										<ul class="i-use">
											{#each i.usage as line, n (n)}
												<li>{line}</li>
											{/each}
										</ul>
									{/if}
									{#if u?.note && (u.command || !u.outdated)}
										<p class="i-note">{u.note}</p>
									{/if}
								</li>
							{/each}
						</ul>
						<h3 class="sec-h label-tech">
							Projekty
							{#if projektyVybraneho.length}<span class="sec-n">{projektyVybraneho.length}</span>{/if}
						</h3>
						{#if !projekty.dto}
							<p class="pr-empty">
								{projekty.nacita ? 'hledám projekty v indexu souborů…' : projekty.chyba || ''}
							</p>
						{:else if !projektyVybraneho.length}
							<p class="pr-empty">Žádný nalezený projekt ho nepoužívá.</p>
						{:else}
							<ul class="pr-list">
								{#each projektyVybraneho.slice(0, 40) as p (p.id)}
									<li>
										<button class="pr-row" title="Otevřít v záložce Projekty" onclick={() => otevritProjekt(p)}>
											{#if p.git}<FolderGit2 size={14} />{:else}<Folder size={14} />{/if}
											<span class="pr-name">{p.name}</span>
											<span class="pr-path mono">{p.path}</span>
										</button>
									</li>
								{/each}
							</ul>
							{#if projektyVybraneho.length > 40}
								<p class="pr-empty">a dalších {projektyVybraneho.length - 40} — celý seznam je v záložce Projekty</p>
							{/if}
						{/if}
						<p class="legend">
							aktivní = verze, kterou spustí nový terminál · aktualizační příkaz je vždy od
							správce, který instalaci spravuje, a spustí se až po kliknutí v konzoli
						</p>
					{/if}
				</div>

				{#if konzole.cil}
					<DevConsole />
				{/if}
			</section>
		</div>
	{/if}
	{/if}
</div>

<style>
	/* Sdílený vzhled seznamu a detailu: používají ho i podstránky
	   (lib/DevProjekty, DevKnihovny, DevSystem), proto :global pod .page —
	   jinak by každá nesla vlastní kopii stejných pravidel. */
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
		flex-wrap: wrap;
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
	.sub-warn {
		color: var(--warn);
	}
	.filter {
		margin-left: auto;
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
	.page :global(.refresh),
	.check-btn {
		background: none;
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		color: var(--text-dim);
		padding: 5px 7px;
		cursor: pointer;
		display: grid;
		place-items: center;
	}
	.check-btn {
		display: flex;
		align-items: center;
		gap: 6px;
		font: inherit;
		font-size: var(--fs-sm);
		padding: 5px 10px;
		white-space: nowrap;
	}
	.page :global(.refresh:hover:not(:disabled)),
	.check-btn:hover:not(:disabled) {
		color: var(--text);
		border-color: var(--border-strong);
	}
	.page :global(.refresh:disabled),
	.check-btn:disabled {
		cursor: default;
	}
	/* Točí se jen ikona (viz Programs — globální „spin" by roztočil
	   celé tlačítko). */
	.page :global(.refresh.spinning svg),
	.check-btn.spinning :global(svg) {
		animation: refresh-spin 1.1s linear infinite;
	}
	@keyframes refresh-spin {
		to {
			transform: rotate(360deg);
		}
	}
	.push {
		margin-left: auto;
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
	.seg button:hover {
		color: var(--text);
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
	.check-err {
		margin: -6px 0 0;
		font-size: var(--fs-sm);
		color: var(--danger);
	}

	.page :global(.cols) {
		display: grid;
		grid-template-columns: minmax(320px, 420px) 1fr;
		gap: 14px;
		min-height: 0;
		flex: 1;
	}
	.page :global(.list) {
		list-style: none;
		margin: 0;
		padding: 0;
		overflow-y: auto;
		border: 1px dashed var(--border);
		border-radius: var(--radius);
		background: var(--surface);
	}
	.page :global(.grp-head) {
		position: sticky;
		top: 0;
		background: rgba(22, 23, 28, 0.92);
		padding: 5px 12px 4px;
		font-size: var(--fs-2xs);
		color: var(--text-faint);
		border-bottom: 1px dashed var(--border);
		z-index: 1;
	}
	.page :global(.empty-row) {
		padding: 18px 12px;
		color: var(--text-faint);
		font-size: var(--fs-xs);
	}
	.page :global(.row) {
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
	.page :global(.row:hover) {
		background: var(--surface-hover);
	}
	.page :global(.row.active) {
		background: var(--surface-hover);
		box-shadow: inset 2px 0 0 var(--accent);
	}
	.page :global(.row-main) {
		display: flex;
		flex-direction: column;
		min-width: 0;
		flex: 1;
	}
	.page :global(.row-title) {
		font-size: var(--fs-lg);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.page :global(.row-pub) {
		font-size: var(--fs-xs);
		color: var(--text-faint);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.page :global(.row-ver) {
		font-size: var(--fs-2xs);
		color: var(--text-faint);
		max-width: 96px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	/* Tečka „je novější verze" — jantarová, ne červená: zastaralý
	   nástroj není porucha. */
	.page :global(.upd-dot) {
		width: 7px;
		height: 7px;
		border-radius: 50%;
		background: var(--warn);
		box-shadow: var(--glow-warn);
		flex: none;
	}

	/* Detail: nahoře instalace, dole (je-li otevřená) konzole. Každá
	   polovina roluje zvlášť, ať dlouhý výstup neodsune instalace. */
	.page :global(.detail) {
		border: 1px dashed var(--border);
		border-radius: var(--radius);
		background: var(--surface);
		min-height: 0;
		display: flex;
		flex-direction: column;
		overflow: hidden;
	}
	.page :global(.d-horni) {
		flex: 1 1 0;
		min-height: 0;
		overflow-y: auto;
		padding: 16px;
	}
	.page :global(.d-head) {
		display: flex;
		align-items: center;
		gap: 12px;
		margin-bottom: 14px;
	}
	.page :global(.d-title) {
		min-width: 0;
		flex: 1;
	}
	.page :global(.d-head h2) {
		font-size: 1.15rem;
		font-weight: 600;
		margin: 0;
	}
	.page :global(.d-meta) {
		font-size: var(--fs-md);
		color: var(--text-dim);
	}
	.inst-list {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 6px;
	}
	.inst {
		display: flex;
		flex-direction: column;
		gap: 6px;
		padding: 10px 12px;
		background: var(--panel);
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
	}
	.inst.act {
		box-shadow: inset 2px 0 0 color-mix(in srgb, var(--ok) 70%, transparent);
	}
	.i-top {
		display: flex;
		align-items: center;
		gap: 8px;
		flex-wrap: wrap;
	}
	.i-ver {
		font-size: var(--fs-xl);
		color: var(--text);
	}
	.i-badge {
		font-size: var(--fs-2xs);
		border-radius: 999px;
		padding: 1px 8px;
		border: 1px solid var(--border-strong);
		color: var(--text-dim);
	}
	.i-badge.ok {
		color: var(--ok);
		border-color: color-mix(in srgb, var(--ok) 40%, transparent);
	}
	.m-src {
		font-size: var(--fs-2xs);
		text-transform: uppercase;
		letter-spacing: 0.06em;
		padding: 2px 7px;
		border-radius: 999px;
		border: 1px solid var(--border-strong);
		color: var(--text-dim);
		max-width: 260px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.i-upd {
		margin-left: auto;
		font-family: var(--font-mono);
		font-size: var(--fs-xs);
		color: var(--text-faint);
	}
	.i-upd.ok {
		color: var(--ok);
	}
	.i-upd.warn {
		color: var(--warn);
	}
	.i-upd.wait {
		animation: pulse 1.2s ease infinite;
	}
	@keyframes pulse {
		50% {
			opacity: 0.35;
		}
	}
	.i-own {
		font-size: var(--fs-xs);
		color: var(--text-faint);
	}
	.upd-btn {
		display: flex;
		align-items: center;
		gap: 6px;
		background: var(--panel);
		border: 1px solid color-mix(in srgb, var(--warn) 40%, var(--border));
		border-radius: var(--radius-sm);
		color: var(--warn);
		font: inherit;
		font-size: var(--fs-sm);
		padding: 4px 11px;
		cursor: pointer;
		white-space: nowrap;
	}
	.upd-btn:hover:not(:disabled) {
		border-color: var(--warn);
	}
	.upd-btn:disabled {
		opacity: 0.5;
		cursor: default;
	}
	.i-path {
		font-size: var(--fs-md);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		direction: rtl;
		text-align: left;
	}
	.page :global(.m-link) {
		background: none;
		border: none;
		padding: 0;
		color: var(--text-dim);
		cursor: pointer;
		min-width: 0;
	}
	.page :global(.m-link:hover) {
		color: var(--accent);
		text-decoration: underline;
		text-underline-offset: 3px;
	}
	.i-use {
		list-style: none;
		margin: 0;
		padding: 0 0 0 10px;
		border-left: 1px dotted var(--border-strong);
		display: flex;
		flex-direction: column;
		gap: 2px;
		font-size: var(--fs-sm);
		color: var(--text-dim);
	}
	.i-note {
		margin: 0;
		font-size: var(--fs-xs);
		color: var(--text-faint);
		line-height: 1.45;
	}
	.sec-h {
		margin: 16px 0 6px;
		font-size: var(--fs-2xs);
		color: var(--text-faint);
		font-weight: 500;
		display: flex;
		align-items: baseline;
		gap: 8px;
	}
	.sec-n {
		font-family: var(--font-mono);
	}
	.pr-empty {
		margin: 0;
		font-size: var(--fs-sm);
		color: var(--text-faint);
	}
	.pr-list {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		max-height: 220px;
		overflow-y: auto;
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		background: var(--panel);
	}
	.pr-row {
		width: 100%;
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 5px 10px;
		background: none;
		border: none;
		border-bottom: 1px dashed var(--border);
		color: var(--text-dim);
		font: inherit;
		text-align: left;
		cursor: pointer;
		min-width: 0;
	}
	.pr-row:hover {
		background: var(--surface-hover);
		color: var(--text);
	}
	.pr-name {
		color: var(--text);
		font-size: var(--fs-md);
		flex: none;
		max-width: 45%;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.pr-path {
		font-size: var(--fs-xs);
		color: var(--text-faint);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		direction: rtl;
		text-align: left;
		min-width: 0;
	}
	.page :global(.legend) {
		margin-top: 10px;
		font-size: var(--fs-xs);
		color: var(--text-faint);
	}
	.page :global(.mono) {
		font-family: var(--font-mono);
	}
	.page :global(.d-none-sel) {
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
	.page :global(.d-none-sel p) {
		margin: 0;
		max-width: 38ch;
		line-height: 1.5;
	}
	.page :global(.empty) {
		color: var(--text-faint);
		font-size: var(--fs-lg);
		padding: 18px;
	}
</style>
