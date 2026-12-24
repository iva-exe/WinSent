<script>
	import { posuvne } from '$lib/posuvne.js';
	// Network (v9, SPEC kap. 12) — spojení per aplikace.
	//
	// „Chrome má 40 spojení, kam vedou" — Task Manager tohle per
	// aplikace neumí. Seznam aplikací vlevo, spojení vybrané aplikace
	// vpravo; stejná stavba jako Programs (jedna aplikace, jeden jazyk).
	//
	// Zásady ze SPEC 12.2: ukazujeme KAM a KOLIK, nikdy CO — obsah
	// paketů se nečte. A signály, ne verdikty: naslouchající port je
	// informace („otevřená brána dovnitř"), ne poplach.
	import { onMount } from 'svelte';
	import { goto } from '$app/navigation';
	import { invoke } from '@tauri-apps/api/core';
	import { openMenu, akceKopirovat, akceOtevritUmisteni, oddelovac } from '$lib/itemmenu.svelte.js';
	import { page } from '$app/state';
	import {
		Search,
		ArrowDown,
		ArrowUp,
		ArrowUpRight,
		Ear,
		ExternalLink,
		List,
		Globe,
		Workflow,
		Network as NetIcon
	} from 'lucide-svelte';
	import AppIcon from '$lib/AppIcon.svelte';
	import SitGraf from '$lib/SitGraf.svelte';
	import MapaSite from '$lib/MapaSite.svelte';
	import LanSit from '$lib/LanSit.svelte';
	import { hlidka } from '$lib/lanhlidka.svelte.js';
	import { prefs, setPref } from '$lib/prefs.svelte.js';
	import { fmtObjem } from '$lib/barvy.js';

	const POHLEDY = [
		['seznam', 'Seznam', List],
		['mapa', 'Mapa', Globe],
		['lan', 'Lokální síť', Workflow]
	];

	let rows = $state([]);
	// Předvyplněné hledání z jiné sekce (pravý klik → Najít zde).
	// Bez tohohle by odkaz jen přepnul stránku a uživatel by pak
	// hledal ručně to, na co zrovna klikal.
	let filter = $state(page.url.searchParams.get('q') ?? '');
	let selectedKey = $state(null);
	let loadError = $state('');

	// Ikony aplikací — stejný mechanismus jako Tasks a Programs.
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

	// Klíče, ke kterým služba ikonu nemá (a `pid:` bez identity) — AppIcon
	// pak řekne hostiteli o zálohu podle PID prvního spojení.
	let bezIkony = $state({});

	async function fetchIcon(key) {
		if (key.startsWith('pid:')) {
			bezIkony[key] = true;
			return;
		}
		const st = iconState.get(key) ?? 0;
		if (st >= 6 || st === 'done') return;
		iconState.set(key, st + 1);
		try {
			const icon = await invoke('query_icon', { identityKey: key });
			if (icon) {
				iconUrls[key] = rgbaToUrl(icon);
				iconState.set(key, 'done');
			} else {
				bezIkony[key] = true;
			}
		} catch {
			/* služba mimo — zkusí se příště */
		}
	}

	// Aplikace, které za posledních 24 h něco přenesly. Zůstávají
	// v seznamu, i když už neběží.
	let den = $state([]);
	async function nactiDen() {
		if (document.hidden) return;
		try {
			den = await invoke('query_net_apps', { from: Math.floor(Date.now() / 1000) - 86400 });
			for (const r of den) fetchIcon(r.identity_key);
		} catch {
			/* služba mimo — seznam ukáže aspoň to, co běží */
		}
	}

	async function load() {
		if (document.hidden) return;
		try {
			rows = await invoke('query_network');
			loadError = '';
			for (const r of rows.slice(0, 100)) fetchIcon(r.identity_key);
		} catch (e) {
			loadError = String(e);
		}
	}

	onMount(() => {
		load();
		nactiDen();
		// Snapshot tabulky spojení po 2 s je levný (SPEC 12.3); PTR
		// jména se doplňují postupně, jak je resolver na pozadí stíhá.
		const t = setInterval(load, 2000);
		const t2 = setInterval(nactiDen, 10000);
		return () => {
			clearInterval(t);
			clearInterval(t2);
		};
	});

	// Živé aplikace tak, jak je řadí služba, pod nimi ty, které dnes něco
	// přenesly a teď žádné spojení nemají — největší objem první.
	let vsechny = $derived.by(() => {
		const podle = new Map(den.map((d) => [d.identity_key, d]));
		const zive = rows.map((r) => ({ ...r, den: podle.get(r.identity_key) ?? null }));
		const znam = new Set(rows.map((r) => r.identity_key));
		const starsi = den
			.filter((d) => !znam.has(d.identity_key))
			.map((d) => ({
				identity_key: d.identity_key,
				app_name: d.app_name,
				publisher: d.publisher,
				proc_count: 0,
				established: 0,
				listening: 0,
				rx_bps: 0,
				tx_bps: 0,
				conns: [],
				den: d
			}));
		return [...zive, ...starsi];
	});

	let shown = $derived.by(() => {
		const q = filter.trim().toLowerCase();
		if (!q) return vsechny;
		return vsechny.filter(
			(r) =>
				r.app_name.toLowerCase().includes(q) ||
				(r.publisher ?? '').toLowerCase().includes(q) ||
				r.conns.some(
					(c) => c.remote.includes(q) || (c.remote_name ?? '').toLowerCase().includes(q)
				)
		);
	});

	let selected = $derived(vsechny.find((r) => r.identity_key === selectedKey) ?? null);

	// „N procesů" → Tasks se zaskrolováním a trvalým zvýrazněním řádku.
	// Stejný kontrakt jako v Programs: identity_key sem chodí z téhož
	// sampleru, který ho počítá kaskádou (SPEC 4.1), takže je to přesně
	// klíč skupiny v Tasks.
	// Kontextové menu aplikace v síti.
	//
	// Vzdálené adresy se do vyhledávače neposílají — prozrazují, kam se
	// uživatel připojuje, a v záznamu se maskují právě proto. Hledá se
	// tedy aplikace, ne to, s čím mluví.
	function menuSit(e, r) {
		openMenu(e, {
			title: r.app_name,
			subtitle: r.publisher ?? '',
			hledat: [r.app_name, r.publisher],
			kontext: 'aplikace',
			items: [
				r.proc_count
					? {
							label: `Zobrazit ${r.proc_count} procesů`,
							icon: 'cpu',
							run: () => gotoRunning(r.identity_key)
						}
					: null,
				{
					label: 'Najít v Programech',
					icon: 'app',
					run: () => goto(`/programs?q=${encodeURIComponent(r.app_name)}`)
				},
				{
					label: 'Nastavení sítě ve Windows',
					icon: 'shield',
					run: () => invoke('open_settings_page', { page: 'network' })
				},
				oddelovac,
				akceKopirovat(r.app_name)
			]
		});
	}

	function gotoRunning(key) {
		goto('/tasks?hl=' + encodeURIComponent(key));
	}

	// Spojení, jejichž PID sampler nezná, dostávají v collector-net
	// náhradní klíč `pid:<pid>`. Pod tím v Tasks žádná aplikace není,
	// takže tam odkaz neslibujeme a necháme prostý text.
	let hasIdentity = $derived(!!selected?.proc_count && !selected.identity_key.startsWith('pid:'));

	// Skloňování na jednom místě — text se používá v odkazu i v jeho
	// neklikatelné variantě a nesmí se lišit ani o písmeno.
	const procLabel = (n) => `${n} ${n === 1 ? 'proces' : n < 5 ? 'procesy' : 'procesů'}`;

	let totals = $derived.by(() => {
		let est = 0;
		let listen = 0;
		let rx = 0;
		let tx = 0;
		for (const r of rows) {
			est += r.established;
			listen += r.listening;
			rx += r.rx_bps;
			tx += r.tx_bps;
		}
		return { est, listen, rx, tx, apps: rows.length };
	});

	// B/s do čitelné podoby; pod 1 kB/s je to šum — pomlčka.
	function bps(b) {
		if (!b) return null;
		if (b >= 1e6) return (b / 1e6).toFixed(1) + ' MB/s';
		if (b >= 1e3) return (b / 1e3).toFixed(0) + ' kB/s';
		return null;
	}

	// Spojení vybrané aplikace seskupená podle cíle — 40 spojení na
	// tentýž server je jeden řádek s počtem, ne 40 řádků.
	let remoteGroups = $derived.by(() => {
		if (!selected) return [];
		const map = new Map();
		for (const c of selected.conns) {
			if (!c.remote || c.state === 'listen' || c.state === 'udp') continue;
			if (!map.has(c.remote)) {
				map.set(c.remote, {
					remote: c.remote,
					name: c.remote_name,
					ports: new Set(),
					count: 0
				});
			}
			const g = map.get(c.remote);
			g.count += 1;
			g.ports.add(c.remote_port);
			if (!g.name && c.remote_name) g.name = c.remote_name;
		}
		return [...map.values()].sort((a, b) => b.count - a.count);
	});

	let listeningPorts = $derived.by(() => {
		if (!selected) return [];
		return selected.conns
			.filter((c) => c.state === 'listen' || c.state === 'udp')
			.toSorted((a, b) => a.local_port - b.local_port);
	});

	function portsLabel(set) {
		const ports = [...set].sort((a, b) => a - b);
		return ports.length > 4 ? ports.slice(0, 4).join(', ') + '…' : ports.join(', ');
	}
</script>

<div class="page">
	<header class="head">
		<h1>Network</h1>
		<span class="label-tech">
			{totals.apps} aplikací · {totals.est} aktivních · {totals.listen} naslouchá
		</span>
		{#if bps(totals.rx) || bps(totals.tx)}
			<span class="head-rates">
				<span class="rate down"><ArrowDown size={14} />{bps(totals.rx) ?? '—'}</span>
				<span class="rate up"><ArrowUp size={14} />{bps(totals.tx) ?? '—'}</span>
			</span>
		{/if}
		<div class="filter">
			<Search size={16} />
			<input
				placeholder={prefs.sitPohled === 'lan' ? 'hledat zařízení, adresu, výrobce…' : 'hledat aplikaci, adresu, doménu…'}
				bind:value={filter}
			/>
		</div>
	</header>

	<div class="seg" use:posuvne>
		{#each POHLEDY as [id, jmeno, Ikona] (id)}
			<button class:on={prefs.sitPohled === id} onclick={() => setPref('sitPohled', id)}>
				<Ikona size={14} /> {jmeno}
				{#if id === 'lan' && hlidka.nove}<span class="nove" title="nové zařízení v lokální síti">{hlidka.nove}</span>{/if}
			</button>
		{/each}
	</div>

	{#if prefs.sitPohled === 'lan'}
		<LanSit
			{filter}
			ikony={iconUrls}
			{bezIkony}
			nacti={fetchIcon}
			onaplikace={(key) => {
				selectedKey = key;
				setPref('sitPohled', 'seznam');
			}}
			onmapa={() => setPref('sitPohled', 'mapa')}
		/>
	{:else if loadError}
		<p class="empty">Nelze načíst spojení: {loadError}</p>
	{:else if prefs.sitPohled === 'mapa'}
		<MapaSite
			rows={shown}
			ikony={iconUrls}
			{bezIkony}
			onaplikace={(key) => {
				selectedKey = key;
				setPref('sitPohled', 'seznam');
			}}
		/>
	{:else}
		<div class="cols">
			<ul class="list" use:posuvne={{ vyber: '.row.active', druh: 'radek' }}>
				{#each shown as r (r.identity_key)}
					<li>
						<button
							class="row"
							oncontextmenu={(e) => menuSit(e, r)}
							class:active={selectedKey === r.identity_key}
							onclick={() => (selectedKey = r.identity_key)}
						>
							<AppIcon
								src={iconUrls[r.identity_key]}
								name={r.app_name}
								size={20}
								klic={r.identity_key}
								pid={r.conns?.[0]?.pid ?? 0}
								zaloha={!!bezIkony[r.identity_key]}
							/>
							<span class="row-main">
								<span class="row-title">{r.app_name}</span>
								<span class="row-pub">{r.publisher ?? '—'}</span>
							</span>
							<span class="row-stats">
								{#if bps(r.rx_bps)}
									<span class="stat down" title="stahuje">
										<ArrowDown size={13} />{bps(r.rx_bps)}
									</span>
								{/if}
								{#if bps(r.tx_bps)}
									<span class="stat up" title="odesílá">
										<ArrowUp size={13} />{bps(r.tx_bps)}
									</span>
								{/if}
								{#if r.established}
									<span class="stat" title="aktivní spojení">
										<ArrowUpRight size={14} />{r.established}
									</span>
								{/if}
								{#if r.listening}
									<span class="stat dim" title="naslouchající porty">
										<Ear size={14} />{r.listening}
									</span>
								{/if}
								{#if !r.conns.length && r.den}
									<span class="stat dim" title="přeneseno za posledních 24 h — teď bez spojení">
										{fmtObjem(r.den.rx + r.den.tx)}
									</span>
								{/if}
							</span>
						</button>
					</li>
				{:else}
					<li class="empty">{filter ? 'Nic neodpovídá hledání.' : 'Načítám spojení…'}</li>
				{/each}
			</ul>

			<section class="detail">
				{#if !selected}
					<div class="d-none-sel">
						<NetIcon size={30} />
						<p>Vyber aplikaci — uvidíš, kam se připojuje a na čem naslouchá.</p>
					</div>
				{:else}
					<div class="d-head">
						<AppIcon
							src={iconUrls[selected.identity_key]}
							name={selected.app_name}
							size={30}
							klic={selected.identity_key}
							pid={selected.conns?.[0]?.pid ?? 0}
							zaloha={!!bezIkony[selected.identity_key]}
						/>
						<div>
							<h2>{selected.app_name}</h2>
							<p class="d-sub">
								{selected.publisher ?? '—'} ·
								{#if hasIdentity}
									<button
										class="run-link"
										onclick={() => gotoRunning(selected.identity_key)}
										title="Ukázat v Tasks"
									>
										{procLabel(selected.proc_count)}
										<ExternalLink size={12} />
									</button>
								{:else}
									{selected.proc_count ? procLabel(selected.proc_count) : 'teď neběží nebo nemá spojení'}
								{/if}
								· {selected.conns.length}
								{selected.conns.length === 1
									? 'záznam'
									: selected.conns.length < 5
										? 'záznamy'
										: 'záznamů'}
								{#if bps(selected.rx_bps)}
									· <span class="down">↓ {bps(selected.rx_bps)}</span>{/if}
								{#if bps(selected.tx_bps)}
									· <span class="up">↑ {bps(selected.tx_bps)}</span>{/if}
							</p>
						</div>
					</div>

					<SitGraf klic={selected.identity_key} />

					{#if remoteGroups.length}
						<h3 class="label-tech">// kam se připojuje ({remoteGroups.length})</h3>
						<table>
							<thead>
								<tr><th>Server</th><th>Adresa</th><th>Porty</th><th>Spojení</th></tr>
							</thead>
							<tbody>
								{#each remoteGroups as g (g.remote)}
									<tr>
										<td class="host">
											{#if g.name}{g.name}{:else}<span class="dim">jméno zatím neznáme</span>{/if}
										</td>
										<td class="mono">{g.remote}</td>
										<td class="mono">{portsLabel(g.ports)}</td>
										<td class="num">{g.count}</td>
									</tr>
								{/each}
							</tbody>
						</table>
					{:else}
						<h3 class="label-tech">// kam se připojuje</h3>
						<p class="dim d-empty">Žádná aktivní odchozí spojení.</p>
					{/if}

					{#if listeningPorts.length}
						<h3 class="label-tech">// na čem naslouchá ({listeningPorts.length})</h3>
						<p class="d-note">
							Otevřená brána dovnitř — jiné programy nebo počítače se sem mohou připojit.
							U aplikací je to běžné (místní služby, synchronizace); je to informace, ne poplach.
						</p>
						<table>
							<thead>
								<tr><th>Protokol</th><th>Adresa</th><th>Port</th><th>PID</th></tr>
							</thead>
							<tbody>
								{#each listeningPorts as c, i (c.proto + c.local + c.local_port + i)}
									<tr>
										<td class="mono">{c.proto}</td>
										<td class="mono dim">{c.local}</td>
										<td class="mono">{c.local_port}</td>
										<td class="mono dim">{c.pid}</td>
									</tr>
								{/each}
							</tbody>
						</table>
					{/if}
				{/if}
			</section>
		</div>
	{/if}
</div>

<style>
	.page {
		display: flex;
		flex-direction: column;
		gap: 10px;
		height: 100%;
		min-height: 0;
	}
	.head {
		display: flex;
		align-items: center;
		gap: 12px;
	}
	.head h1 {
		font-size: 1.2rem;
		font-weight: 600;
		margin: 0;
	}
	.seg {
		align-self: flex-start;
		display: inline-flex;
		padding: 2px;
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
	}
	.seg button {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		padding: 4px 11px;
		border: 0;
		border-radius: calc(var(--radius-sm) - 2px);
		background: none;
		color: var(--text-dim);
		font: inherit;
		font-size: var(--fs-sm);
		cursor: pointer;
	}
	.nove {
		padding: 0 5px;
		border-radius: 999px;
		background: var(--warn);
		color: #1b1200;
		font-size: var(--fs-2xs);
		line-height: 1.45;
	}
	.seg button:hover,
	.seg button.on {
		color: var(--text);
	}
	.filter {
		margin-left: auto;
		display: flex;
		align-items: center;
		gap: 6px;
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		padding: 5px 9px;
		color: var(--text-dim);
		background: var(--surface);
		width: 300px;
	}
	.filter input {
		flex: 1;
		min-width: 0;
		background: none;
		border: none;
		outline: none;
		color: var(--text);
		font: inherit;
		font-size: var(--fs-lg);
	}
	.cols {
		display: grid;
		grid-template-columns: minmax(360px, 460px) 1fr;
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
		display: flex;
		align-items: center;
		gap: 10px;
		width: 100%;
		background: none;
		border: none;
		border-bottom: 1px solid var(--border);
		color: var(--text);
		font: inherit;
		text-align: left;
		padding: 9px 12px;
		cursor: pointer;
	}
	.row:hover {
		background: var(--surface-hover);
	}
	.row.active {
		background: var(--surface-hover);
		box-shadow: inset 2px 0 0 var(--accent);
	}
	.row-main {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
		gap: 1px;
	}
	.row-title {
		font-size: var(--fs-xl);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.row-pub {
		font-size: var(--fs-xs);
		color: var(--text-dim);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.row-stats {
		display: flex;
		gap: 8px;
		flex: none;
	}
	.stat {
		display: inline-flex;
		align-items: center;
		gap: 3px;
		font-size: var(--fs-md);
		font-variant-numeric: tabular-nums;
	}
	.stat.dim {
		color: var(--text-dim);
	}
	/* Barvy sítě jako v grafech Tasks: download modrá, upload fialová. */
	.head-rates {
		display: flex;
		gap: 10px;
	}
	.rate {
		display: inline-flex;
		align-items: center;
		gap: 3px;
		font-size: var(--fs-md);
		font-variant-numeric: tabular-nums;
	}
	.down {
		color: var(--net-down);
	}
	.up {
		color: var(--net-up);
	}

	.detail {
		border: 1px dashed var(--border);
		border-radius: var(--radius);
		background: var(--surface);
		padding: 16px;
		overflow-y: auto;
		min-height: 0;
	}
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
	.d-head {
		display: flex;
		align-items: center;
		gap: 12px;
		margin-bottom: 14px;
	}
	.d-head h2 {
		margin: 0;
		font-size: 1.05rem;
		font-weight: 600;
	}
	.d-sub {
		margin: 2px 0 0;
		font-size: var(--fs-sm);
		color: var(--text-dim);
	}
	/* Odkaz „N procesů" → Tasks. Vzhled 1:1 s Programs (.run-link),
	   ať je to napříč sekcemi tentýž prvek, ne dvě podobné věci. */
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
	h3.label-tech {
		margin: 16px 0 6px;
		font-weight: 500;
	}
	.d-note {
		margin: 0 0 8px;
		font-size: var(--fs-sm);
		line-height: 1.4;
		color: var(--text-dim);
	}
	.d-empty {
		font-size: var(--fs-md);
	}

	table {
		width: 100%;
		border-collapse: collapse;
		font-size: var(--fs-md);
	}
	th {
		text-align: left;
		font-family: var(--font-mono);
		font-size: var(--fs-2xs);
		text-transform: uppercase;
		letter-spacing: 0.06em;
		font-weight: 500;
		color: var(--text-faint);
		padding: 4px 10px 4px 0;
		border-bottom: 1px solid var(--border);
	}
	td {
		padding: 5px 10px 5px 0;
		border-bottom: 1px solid var(--border);
		vertical-align: top;
	}
	.host {
		word-break: break-all;
	}
	.mono {
		font-family: var(--font-mono);
		font-size: var(--fs-sm);
	}
	.num {
		font-variant-numeric: tabular-nums;
	}
	.dim {
		color: var(--text-dim);
	}
	.empty {
		color: var(--text-dim);
		font-size: var(--fs-lg);
		padding: 14px;
	}
</style>
