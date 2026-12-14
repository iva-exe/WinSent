<script>
	// Dev tools → Knihovny: globálně nainstalované balíčky po správcích
	// (npm, pip každého Pythonu, cargo install, Scoop, Chocolatey, vcpkg,
	// .NET) a jejich mezipaměti na disku. Výpis jde bez sítě; „novější
	// existuje" se ptá správce až na kliknutí, protože jde na internet.
	import { onMount } from 'svelte';
	import { invoke } from '@tauri-apps/api/core';
	import { Library, CloudDownload, RefreshCw, HardDrive } from 'lucide-svelte';
	import DevIkona from '$lib/DevIkona.svelte';
	import { openMenu, akceKopirovat, akceOtevritUmisteni, oddelovac } from '$lib/itemmenu.svelte.js';
	import {
		knihovny,
		nacistKnihovny,
		nacistVelikosti,
		zkontrolovatSpravce,
		kdyzViditelne,
		pocet,
		fmtVelikost,
		fmtDatum
	} from '$lib/devdata.svelte.js';

	const SKUPINY = [
		{ id: 'pm', label: 'Správci balíčků', kinds: ['npm', 'pip', 'cargo', 'scoop', 'choco', 'vcpkg'] },
		{ id: 'rt', label: 'Běhová prostředí', kinds: ['dotnet'] },
		{ id: 'cache', label: 'Úložiště a mezipaměti', kinds: ['nuget', 'maven', 'gradle', 'go'] }
	];

	const sedi = (b, f) => !f || b.name.toLowerCase().includes(f) || (b.note ?? '').toLowerCase().includes(f);

	let f = $derived(knihovny.filter.trim().toLowerCase());

	let skupiny = $derived.by(() => {
		const m = (knihovny.dto?.managers ?? []).filter(
			(x) => !f || x.name.toLowerCase().includes(f) || x.packages.some((b) => sedi(b, f))
		);
		const g = SKUPINY.map((s) => ({ ...s, items: m.filter((x) => s.kinds.includes(x.kind)) }));
		const zbytek = m.filter((x) => !SKUPINY.some((s) => s.kinds.includes(x.kind)));
		if (zbytek.length) g.push({ id: 'ost', label: 'Ostatní', kinds: [], items: zbytek });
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
			items: [akceKopirovat(b.name), akceKopirovat(b.version, 'Kopírovat verzi')]
		});
	}

	function menuCache(e, c) {
		openMenu(e, {
			title: c.label,
			subtitle: c.path,
			hledat: [c.label],
			items: [akceOtevritUmisteni(c.path), oddelovac, akceKopirovat(c.path, 'Kopírovat cestu')]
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
		<ul class="list">
			{#if !skupiny.length}
				<li class="empty-row label-tech">
					{#if !knihovny.dto}
						čtu seznamy správců balíčků…
					{:else if f}
						hledání „{knihovny.filter.trim()}" nic nenašlo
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
		</ul>

		<section class="detail">
			<div class="d-horni">
				{#if !vybrany}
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
								class:spinning={knihovny.kontroluje.has(vybrany.id)}
								disabled={knihovny.kontroluje.has(vybrany.id)}
								title="Zeptá se správce na novější verze (jde na internet, nic neinstaluje)"
								onclick={() => zkontrolovatSpravce(vybrany.id)}
							>
								<CloudDownload size={15} />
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
										<td class="k-name">{b.name}</td>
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
					{:else if !vybrany.error && !vybrany.caches.length}
						<p class="k-info">Nic nainstalovaného.</p>
					{/if}

					{#if vybrany.caches.length}
						<h3 class="sec-h label-tech">
							Na disku
							<button
								class="refresh small"
								class:spinning={knihovny.nacitaVelikosti}
								disabled={knihovny.nacitaVelikosti}
								title="Přepočítat velikosti (projde složky znovu)"
								onclick={() => nacistVelikosti(true)}
							>
								<RefreshCw size={12} />
							</button>
						</h3>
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
	.check-btn.spinning :global(svg) {
		animation: k-spin 1.1s linear infinite;
	}
	@keyframes k-spin {
		to {
			transform: rotate(360deg);
		}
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
	.sec-h {
		margin: 18px 0 8px;
		font-size: var(--fs-2xs);
		color: var(--text-faint);
		font-weight: 500;
		display: flex;
		align-items: center;
		gap: 8px;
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
