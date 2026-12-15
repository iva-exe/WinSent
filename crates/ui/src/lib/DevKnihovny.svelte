<script>
	import { posuvne } from '$lib/posuvne.js';
	// Dev tools → Knihovny: globálně nainstalované balíčky po správcích
	// (npm, pip každého Pythonu, cargo install, Scoop, Chocolatey, vcpkg,
	// .NET) a jejich mezipaměti na disku. Výpis jde bez sítě; „novější
	// existuje" se ptá správce až na kliknutí, protože jde na internet.
	//
	// „Ve projektech" (poslední skupina vlevo): frameworky a knihovny, které
	// deklarují místní projekty (Svelte, React, Tauri, Tokio, Django…),
	// s verzí po projektech. Čte se ze souborů projektů až po výběru.
	import { onMount, untrack } from 'svelte';
	import { invoke } from '@tauri-apps/api/core';
	import { Library, SearchCheck, RefreshCw, HardDrive, LoaderCircle, Layers } from 'lucide-svelte';
	import DevIkona from '$lib/DevIkona.svelte';
	import { symbolBalicku } from '$lib/symboly.js';
	import SymIkona from '$lib/SymIkona.svelte';
	import ZalozniIkona from '$lib/ZalozniIkona.svelte';
	import DevSekce from '$lib/DevSekce.svelte';
	import { openMenu, akceKopirovat, oddelovac } from '$lib/itemmenu.svelte.js';
	import {
		knihovny,
		nacistKnihovny,
		nacistVelikosti,
		zkontrolovatSpravce,
		kdyzViditelne,
		pocet,
		fmtVelikost,
		fmtDatum,
		stranka,
		projekty,
		frameworky,
		nacistFrameworky
	} from '$lib/devdata.svelte.js';

	/// Id položky „Ve projektech" v seznamu (správci mají id z hostitele).
	const VE_PROJEKTECH = '\u0000ve-projektech';
	const EKOSYSTEM = { npm: 'JavaScript', cargo: 'Rust', python: 'Python', java: 'Java' };
	const IKONA_EKOSYSTEMU = { npm: 'node', cargo: 'rust', python: 'python', java: 'java' };

	let veProjektech = $derived(knihovny.vybrany === VE_PROJEKTECH);

	$effect(() => {
		if (veProjektech) untrack(() => nacistFrameworky(false));
	});

	let fw = $derived.by(() => {
		const list = frameworky.dto?.frameworks ?? [];
		if (!f) return list;
		return list.filter(
			(x) =>
				x.name.toLowerCase().includes(f) ||
				x.uses.some((u) => u.package.toLowerCase().includes(f) || u.project_name.toLowerCase().includes(f))
		);
	});
	const projektu = (x) => new Set(x.uses.map((u) => u.project_id)).size;

	function otevritProjekt(u) {
		projekty.vybrany = u.project_id;
		stranka.zalozka = 'projekty';
	}

	const SKUPINY = [
		{ id: 'pm', label: 'Správci balíčků', kinds: ['npm', 'pip', 'cargo', 'scoop', 'choco', 'vcpkg'] },
		{ id: 'rt', label: 'Běhová prostředí', kinds: ['dotnet'] },
		{ id: 'cache', label: 'Úložiště a mezipaměti', kinds: ['nuget', 'maven', 'gradle', 'go'] }
	];

	const sedi = (b, f) => !f || b.name.toLowerCase().includes(f) || (b.note ?? '').toLowerCase().includes(f);

	let f = $derived(knihovny.filter.trim().toLowerCase());

	/// Filtr seznamu: vše, jen správci s novější verzí, nebo jedna skupina.
	const REZIMY = [
		{ id: 'vse', label: 'vše' },
		{ id: 'zastarale', label: 's novější verzí' },
		{ id: 'pm', label: 'správci' },
		{ id: 'cache', label: 'mezipaměti' }
	];

	let skupiny = $derived.by(() => {
		const r = knihovny.rezim;
		const m = (knihovny.dto?.managers ?? []).filter(
			(x) =>
				(!f || x.name.toLowerCase().includes(f) || x.packages.some((b) => sedi(b, f))) &&
				(r !== 'zastarale' || x.packages.some((b) => b.outdated))
		);
		const g = SKUPINY.filter((s) => r === 'vse' || r === 'zastarale' || s.id === r).map((s) => ({
			...s,
			items: m.filter((x) => s.kinds.includes(x.kind))
		}));
		const zbytek = m.filter((x) => !SKUPINY.some((s) => s.kinds.includes(x.kind)));
		if (zbytek.length && (r === 'vse' || r === 'zastarale'))
			g.push({ id: 'ost', label: 'Ostatní', kinds: [], items: zbytek });
		return g.filter((x) => x.items.length);
	});

	let vybrany = $derived(
		(knihovny.dto?.managers ?? []).find((m) => m.id === knihovny.vybrany) ?? null
	);
	let balicky = $derived(
		vybrany
			? vybrany.packages.filter((b) => sedi(b, f) || vybrany.name.toLowerCase().includes(f))
			: []
	);
	const zastaralych = (m) => m.packages.filter((b) => b.outdated).length;

	const velikostSpravce = (m) =>
		m.caches.reduce((s, c) => s + (knihovny.velikosti.get(c.id)?.bytes ?? 0), 0);

	onMount(() =>
		kdyzViditelne(async () => {
			await nacistKnihovny(false);
			// Velikosti až po seznamu: procházení mezipamětí trvá sekundy
			// a seznam na ně nemá čekat. Hostitel je pak drží v paměti.
			nacistVelikosti(false);
		})
	);

	function menuBalicku(e, b) {
		openMenu(e, {
			title: b.name,
			subtitle: b.version ?? '',
			hledat: [b.name],
			items: [
				akceKopirovat(b.name),
				akceKopirovat(b.version, 'Kopírovat verzi'),
				b.version && akceKopirovat(`${b.name}@${b.version}`, 'Kopírovat název@verze')
			]
		});
	}

	function menuCache(e, c) {
		openMenu(e, {
			title: c.label,
			subtitle: c.path,
			hledat: [c.label],
			items: [
				{ label: 'Otevřít složku', icon: 'folder', disabled: !c.path, run: () => otevrit(c.path) },
				oddelovac,
				akceKopirovat(c.path, 'Kopírovat cestu')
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
</script>

{#if knihovny.chyba}
	<p class="empty">Knihovny nejde zjistit: {knihovny.chyba}</p>
{:else}
	<div class="cols">
		<ul class="list" use:posuvne={{ vyber: '.row.active', druh: 'radek' }}>
			<li class="list-filtr">
				<div class="mini-seg" use:posuvne role="radiogroup" aria-label="Filtr knihoven">
					{#each REZIMY as r (r.id)}
						<button
							role="radio"
							aria-checked={knihovny.rezim === r.id}
							class:on={knihovny.rezim === r.id}
							onclick={() => (knihovny.rezim = r.id)}>{r.label}</button
						>
					{/each}
				</div>
			</li>
			{#if !skupiny.length}
				<li class="empty-row label-tech">
					{#if !knihovny.dto}
						čtu seznamy správců balíčků…
					{:else if f}
						hledání „{knihovny.filter.trim()}" nic nenašlo mezi správci
					{:else}
						žádný správce knihoven jsem nenašel
					{/if}
				</li>
			{/if}
			{#each skupiny as g (g.id)}
				<li class="grp-head label-tech">{g.label}</li>
				{#each g.items as m (m.id)}
					{@const z = zastaralych(m)}
					{@const vel = velikostSpravce(m)}
					<li>
						<button class="row" class:active={knihovny.vybrany === m.id} onclick={() => (knihovny.vybrany = m.id)}>
							<DevIkona toolId={m.tool_id} size={19} />
							<span class="row-main">
								<span class="row-title">{m.name}</span>
								<span class="row-pub">
									{#if m.error}
										výpis selhal
									{:else if m.packages.length}
										{pocet(m.packages.length, 'položka', 'položky', 'položek')}
									{:else}
										bez seznamu
									{/if}
									{#if m.caches.length}· {vel ? fmtVelikost(vel) : knihovny.nacitaVelikosti ? 'počítám…' : '—'}{/if}
								</span>
							</span>
							{#if z}
								<span class="upd-dot" title="{z} s novější verzí"></span>
							{/if}
						</button>
					</li>
				{/each}
			{/each}
			<li class="grp-head label-tech">Ve projektech</li>
			<li>
				<button class="row" class:active={veProjektech} onclick={() => (knihovny.vybrany = VE_PROJEKTECH)}>
					<span class="k-ico"><Layers size={18} /></span>
					<span class="row-main">
						<span class="row-title">Frameworky a knihovny</span>
						<span class="row-pub">
							{#if frameworky.dto}
								{pocet(frameworky.dto.frameworks.length, 'položka', 'položky', 'položek')} ·
								{pocet(frameworky.dto.projects_scanned, 'projekt', 'projekty', 'projektů')}
							{:else}
								Svelte, React, Tauri, Tokio, Django… v místních projektech
							{/if}
						</span>
					</span>
				</button>
			</li>
		</ul>

		<section class="detail">
			<div class="d-horni">
				{#if veProjektech}
					<div class="d-head">
						<span class="k-ico big"><Layers size={28} /></span>
						<div class="d-title">
							<h2>Frameworky a knihovny ve projektech</h2>
							<span class="d-meta">
								{#if frameworky.dto}
									z deklarovaných závislostí {pocet(frameworky.dto.projects_scanned, 'projektu', 'projektů', 'projektů')}
									· {fmtDatum(frameworky.dto.scanned_ts)}
								{:else}
									čte package.json, Cargo.toml, requirements.txt… místních projektů
								{/if}
							</span>
						</div>
						<button
							class="refresh"
							disabled={frameworky.nacita}
							title="Znovu přečíst závislosti všech projektů (jen čtení souborů)"
							onclick={() => nacistFrameworky(true)}
						>
							{#if frameworky.nacita}<LoaderCircle size={15} class="k-spin" />{:else}<RefreshCw size={15} />{/if}
						</button>
					</div>
					{#if frameworky.chyba}
						<p class="k-warn">{frameworky.chyba}</p>
					{:else if !frameworky.dto}
						<p class="k-info">čtu závislosti projektů…</p>
					{:else if !fw.length}
						<p class="k-info">
							{f ? `hledání „${knihovny.filter.trim()}" nic nenašlo` : 'Žádný ze sledovaných frameworků jsem v projektech nenašel.'}
						</p>
					{:else}
						<DevSekce id="knihovny:frameworky" title="Frameworky a knihovny" count={fw.length}>
						<ul class="fw-list">
							{#each fw as x (x.id)}
								<li class="fw">
									<div class="fw-head">
										<DevIkona
											toolId={IKONA_EKOSYSTEMU[x.ecosystem]}
											symbol={symbolBalicku(x.id) ?? symbolBalicku(x.name) ?? symbolBalicku(x.uses?.[0]?.package)}
											size={15}
										/>
										<span class="fw-name">{x.name}</span>
										<span class="fw-eko">{EKOSYSTEM[x.ecosystem] ?? x.ecosystem}</span>
										<span class="fw-n mono">{pocet(projektu(x), 'projekt', 'projekty', 'projektů')}</span>
									</div>
									<div class="fw-uses">
										{#each x.uses as u, i (`${u.project_id}\u0000${u.manifest}\u0000${i}`)}
											<button
												class="fw-chip"
												class:faint={!u.installed}
												title="{u.package} v {u.manifest}{u.installed ? '' : ' — nenainstalováno, verze z manifestu'}{u.dev ? ' (dev)' : ''} · otevřít v záložce Projekty"
												onclick={() => otevritProjekt(u)}
											>
												{#if symbolBalicku(u.package)}<SymIkona src={symbolBalicku(u.package)} size={12} mezera />{:else}<ZalozniIkona jmeno="balik" size={12} mezera />{/if}{u.project_name}
												{#if u.version}<span class="mono fw-v">{u.version}</span>{/if}
											</button>
										{/each}
									</div>
								</li>
							{/each}
						</ul>
						<p class="legend">
							verze = nainstalovaná (node_modules, Cargo.lock, .venv), jinak deklarovaná v manifestu
							(šedě) · klik otevře projekt
						</p>
						</DevSekce>
					{/if}
				{:else if !vybrany}
					<div class="d-none-sel">
						<Library size={30} />
						<p>Vyber správce vlevo — uvidíš, co je přes něj nainstalované a kolik místa zabírá jeho mezipaměť.</p>
					</div>
				{:else}
					<div class="d-head">
						<DevIkona toolId={vybrany.tool_id} size={30} />
						<div class="d-title">
							<h2>{vybrany.name}</h2>
							{#if vybrany.path}
								<button class="d-meta m-link mono k-path" title="Otevřít umístění" onclick={() => otevrit(vybrany.path)}>
									{vybrany.path}
								</button>
							{:else if vybrany.detail}
								<span class="d-meta">{vybrany.detail}</span>
							{/if}
						</div>
						{#if vybrany.can_check}
							<button
								class="check-btn"
								disabled={knihovny.kontroluje.has(vybrany.id)}
								title="Zeptá se správce na novější verze (jde na internet, nic neinstaluje)"
								onclick={() => zkontrolovatSpravce(vybrany.id)}
							>
								{#if knihovny.kontroluje.has(vybrany.id)}
									<LoaderCircle size={15} class="k-spin" />
								{:else}
									<SearchCheck size={15} />
								{/if}
								{knihovny.kontroluje.has(vybrany.id) ? 'zjišťuji…' : 'Zjistit novější verze'}
							</button>
						{/if}
					</div>

					{#if vybrany.error}
						<p class="k-warn">{vybrany.error}</p>
					{/if}
					{#if vybrany.check_error}
						<p class="k-warn">Novější verze nejde zjistit: {vybrany.check_error}</p>
					{:else if vybrany.checked_ts}
						<p class="k-info">
							Ověřeno {fmtDatum(vybrany.checked_ts)} ·
							{zastaralych(vybrany)
								? pocet(zastaralych(vybrany), 'balíček má', 'balíčky mají', 'balíčků má') + ' novější verzi'
								: 'všechno je aktuální'}
						</p>
					{/if}

					{#if vybrany.packages.length}
						<DevSekce id="knihovny:balicky" title="Balíčky" count={balicky.length}>
						<table class="k-tab">
							<thead>
								<tr>
									<th>Název</th>
									<th>Verze</th>
									{#if vybrany.checked_ts}<th>Novější</th>{/if}
									<th>Poznámka</th>
								</tr>
							</thead>
							<tbody>
								{#each balicky as b, i (`${b.name}\u0000${i}`)}
									<tr oncontextmenu={(e) => menuBalicku(e, b)}>
										<td class="k-name">
											{#if symbolBalicku(b.name, vybrany.tool_id)}<SymIkona src={symbolBalicku(b.name, vybrany.tool_id)} size={13} mezera />{:else}<ZalozniIkona jmeno="balik" size={13} mezera />{/if}{b.name}
										</td>
										<td class="mono">{b.version ?? '—'}</td>
										{#if vybrany.checked_ts}
											<td class="mono" class:k-new={b.outdated}>{b.outdated ? b.latest : ''}</td>
										{/if}
										<td class="k-note" title={b.note ?? ''}>{b.note ?? ''}</td>
									</tr>
								{/each}
							</tbody>
						</table>
						{#if f && balicky.length < vybrany.packages.length}
							<p class="legend">filtr ukazuje {balicky.length} z {vybrany.packages.length}</p>
						{/if}
						</DevSekce>
					{:else if !vybrany.error && !vybrany.caches.length}
						<p class="k-info">Nic nainstalovaného.</p>
					{/if}

					{#if vybrany.caches.length}
						{#snippet akceDisku()}
							<button
								class="refresh small"
								disabled={knihovny.nacitaVelikosti}
								title="Přepočítat velikosti (projde složky znovu)"
								onclick={() => nacistVelikosti(true)}
							>
								{#if knihovny.nacitaVelikosti}<LoaderCircle size={12} class="k-spin" />{:else}<RefreshCw size={12} />{/if}
							</button>
						{/snippet}
						<DevSekce id="knihovny:disk" title="Na disku" count={vybrany.caches.length} akce={akceDisku}>
						<ul class="caches">
							{#each vybrany.caches as c (c.id)}
								{@const v = knihovny.velikosti.get(c.id)}
								<li class="cache" oncontextmenu={(e) => menuCache(e, c)}>
									<HardDrive size={15} />
									<span class="c-main">
										<span class="c-label">{c.label}</span>
										<button class="m-link mono c-path" title="Otevřít v Průzkumníku" onclick={() => otevrit(c.path)}>
											{c.path}
										</button>
									</span>
									<span class="c-size mono">
										{#if v}
											{v.truncated ? 'víc než ' : ''}{fmtVelikost(v.bytes)}
											<span class="c-files">{v.files.toLocaleString('cs-CZ')} souborů</span>
										{:else}
											{knihovny.nacitaVelikosti ? 'počítám…' : '—'}
										{/if}
									</span>
								</li>
							{/each}
						</ul>
						<p class="legend">
							mezipaměť = stažené balíčky pro příští instalace; správce si ji umí znovu stáhnout.
							WinSent ji jen ukazuje — mazat ji má správce (npm cache clean, pip cache purge…).
						</p>
						</DevSekce>
					{/if}
				{/if}
			</div>
		</section>
	</div>
{/if}

<style>
	.k-path {
		display: block;
		max-width: 100%;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		direction: rtl;
		text-align: left;
		font-size: var(--fs-sm);
	}
	.check-btn {
		background: none;
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		color: var(--text-dim);
		cursor: pointer;
		display: flex;
		align-items: center;
		gap: 6px;
		font: inherit;
		font-size: var(--fs-sm);
		padding: 5px 10px;
		white-space: nowrap;
	}
	.check-btn:hover:not(:disabled) {
		color: var(--text);
		border-color: var(--border-strong);
	}
	.check-btn:disabled {
		cursor: default;
	}
	/* Načítání = jiná ikona (kroužek), ne roztočená původní. */
	:global(.k-spin) {
		animation: k-spin 1s linear infinite;
	}
	@keyframes -global-k-spin {
		to {
			transform: rotate(360deg);
		}
	}
	.k-ico {
		color: var(--text-dim);
		display: inline-grid;
		place-items: center;
		flex: none;
		width: 19px;
	}
	.k-ico.big {
		color: var(--text);
		width: auto;
	}
	.fw-list {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 6px;
	}
	.fw {
		padding: 8px 12px;
		background: var(--panel);
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
	}
	.fw-head {
		display: flex;
		align-items: center;
		gap: 8px;
	}
	.fw-name {
		font-size: var(--fs-lg);
		color: var(--text);
	}
	.fw-eko {
		font-size: var(--fs-2xs);
		text-transform: uppercase;
		letter-spacing: 0.06em;
		color: var(--text-faint);
	}
	.fw-n {
		margin-left: auto;
		font-size: var(--fs-2xs);
		color: var(--text-faint);
	}
	.fw-uses {
		display: flex;
		flex-wrap: wrap;
		gap: 4px;
		margin-top: 6px;
	}
	.fw-chip {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: 999px;
		color: var(--text);
		font: inherit;
		font-size: var(--fs-xs);
		padding: 2px 9px;
		cursor: pointer;
		white-space: nowrap;
	}
	.fw-chip:hover {
		border-color: var(--accent);
	}
	.fw-v {
		font-size: var(--fs-2xs);
		color: var(--text-dim);
	}
	.fw-chip.faint .fw-v {
		color: var(--text-faint);
		font-style: italic;
	}
	.k-warn {
		margin: 0 0 10px;
		font-size: var(--fs-sm);
		color: var(--warn);
	}
	.k-info {
		margin: 0 0 10px;
		font-size: var(--fs-sm);
		color: var(--text-faint);
	}
	.k-tab {
		width: 100%;
		border-collapse: collapse;
		font-size: var(--fs-md);
		table-layout: fixed;
	}
	.k-tab th {
		text-align: left;
		font-weight: 500;
		font-size: var(--fs-2xs);
		color: var(--text-faint);
		text-transform: uppercase;
		letter-spacing: 0.06em;
		padding: 4px 8px;
		border-bottom: 1px solid var(--border);
	}
	.k-tab th:nth-child(1) {
		width: 34%;
	}
	.k-tab th:nth-child(2),
	.k-tab th:nth-child(3) {
		width: 16%;
	}
	.k-tab td {
		padding: 4px 8px;
		border-bottom: 1px dashed var(--border);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.k-tab tr:hover td {
		background: var(--surface-hover);
	}
	.k-tab td.mono {
		font-size: var(--fs-sm);
		color: var(--text-dim);
	}
	.k-name {
		color: var(--text);
	}
	.k-new {
		color: var(--warn) !important;
	}
	.k-note {
		font-size: var(--fs-xs);
		color: var(--text-faint);
	}
	.refresh.small {
		padding: 3px 4px;
	}
	.caches {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 6px;
	}
	.cache {
		display: flex;
		align-items: center;
		gap: 10px;
		padding: 8px 12px;
		background: var(--panel);
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		color: var(--text-dim);
	}
	.c-main {
		display: flex;
		flex-direction: column;
		min-width: 0;
		flex: 1;
	}
	.c-label {
		color: var(--text);
		font-size: var(--fs-md);
	}
	.c-path {
		font-size: var(--fs-xs);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		direction: rtl;
		text-align: left;
	}
	.c-size {
		font-size: var(--fs-md);
		color: var(--text);
		text-align: right;
		display: flex;
		flex-direction: column;
		align-items: flex-end;
		white-space: nowrap;
	}
	.c-files {
		font-size: var(--fs-2xs);
		color: var(--text-faint);
	}
</style>
