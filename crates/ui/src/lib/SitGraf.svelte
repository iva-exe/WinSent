<script>
	// Network → panel programu: kolik za posledních 24 h stáhl a odeslal.
	// Stejná osa jako v Tasks, jen sloupce; klik na sloupec ukáže, s kým
	// tehdy mluvil, bez kliku je pod grafem to, co běží právě teď.
	//
	// Služba ukládá jen součty (kam a kolik), obsah přenosů nečte.
	import { onMount, untrack } from 'svelte';
	import { invoke } from '@tauri-apps/api/core';
	import LiveChart from '$lib/LiveChart.svelte';
	import { Osa } from '$lib/osa.svelte.js';
	import { fmtObjem } from '$lib/barvy.js';
	import { sluzbaPortu } from '$lib/porty.js';

	const props = $props();
	// Rodič si vybranou aplikaci skládá s každým načtením znovu; odvozená
	// hodnota pustí dál jen skutečnou změnu klíče, ne každý nový objekt.
	const klic = $derived(props.klic);

	const DEN = 86400;
	// „Právě teď" = poslední půlminuta; kratší okno by u stahování po
	// kouscích pořád problikávalo.
	const ZIVE_S = 30;

	const osa = new Osa(DEN);
	let ts = $state.raw([]);
	let rx = $state.raw([]);
	let tx = $state.raw([]);
	let od = $state(null);
	let ted = $state(Math.floor(Date.now() / 1000));
	let hover = $state(null);
	// Vybraný sloupec { od, do, rx, tx }, nebo null = živě.
	let vybrano = $state(null);
	let cile = $state([]);
	let nacteno = $state(false);
	let chyba = $state('');

	const ziveOd = () => Math.floor(Date.now() / 1000) - ZIVE_S;

	async function nacti(odkdy) {
		const k = klic;
		const now = Math.floor(Date.now() / 1000);
		const r = await invoke('query_net_history', { identityKey: k, from: odkdy, to: now });
		if (k !== klic) return false;
		// Odpověď přepíše všechno od svého začátku: poslední kbelík se
		// ještě plní, takže se jen přidávat nedá.
		const i = ts.findIndex((t) => t >= odkdy);
		const n = i === -1 ? ts.length : i;
		const stare = ts.findIndex((t) => t > now - DEN - 600);
		const z = Math.min(Math.max(stare, 0), n);
		ts = [...ts.slice(z, n), ...r.body.map((b) => b[0])];
		rx = [...rx.slice(z, n), ...r.body.map((b) => b[1])];
		tx = [...tx.slice(z, n), ...r.body.map((b) => b[2])];
		od = r.od || null;
		ted = now;
		return true;
	}

	async function nactiCile() {
		const k = klic;
		const v = vybrano;
		const r = await invoke('query_net_detail', {
			identityKey: k,
			from: v ? v.od : ziveOd(),
			to: v ? v.do - 1 : Math.floor(Date.now() / 1000)
		});
		if (k === klic && v?.od === vybrano?.od && v?.do === vybrano?.do) {
			cile = r;
			nacteno = true;
		}
	}

	// Dokud jednou neprojde celý den, žádá se znovu celý; ze samých
	// přírůstků by součet za 24 h byl jen za pár minut.
	let celyDen = false;
	async function obnov() {
		if (document.hidden) return;
		try {
			const now = Math.floor(Date.now() / 1000);
			// Přírůstek sahá minutu zpátky, po delší pauze až k poslednímu načtení.
			if (await nacti(celyDen ? Math.min(now, ted) - 60 : now - DEN)) celyDen = true;
			await nactiCile();
			chyba = '';
		} catch (e) {
			chyba = String(e);
		}
	}

	$effect(() => {
		klic;
		untrack(() => {
			ts = [];
			rx = [];
			tx = [];
			vybrano = null;
			cile = [];
			nacteno = false;
			celyDen = false;
			obnov();
		});
	});
	$effect(() => {
		vybrano;
		untrack(() => nactiCile().catch(() => {}));
	});
	onMount(() => {
		const t = setInterval(obnov, 2000);
		return () => clearInterval(t);
	});

	const soucet = $derived({
		rx: rx.reduce((a, b) => a + b, 0),
		tx: tx.reduce((a, b) => a + b, 0)
	});
	const cteni = $derived(vybrano ?? hover);
	const cas = (t) =>
		new Date(t * 1000).toLocaleTimeString('cs-CZ', {
			hour: '2-digit',
			minute: '2-digit',
			...(osa.span < 3600 ? { second: '2-digit' } : {})
		});
	const usek = (s) => `${cas(s.od)}–${cas(s.do)}`;

	// Seznam je vidět celý. Živý se ale mění po dvou vteřinách, takže se
	// místo jen přidává, ať spojení pod ním neposkakují nahoru a dolů.
	let vyskaCilu = $state(0);
	let nejvyssi = $state(0);
	$effect(() => {
		if (vyskaCilu > untrack(() => nejvyssi)) nejvyssi = vyskaCilu;
	});
	$effect(() => {
		klic;
		vybrano;
		nejvyssi = 0;
	});

	let obal;
	function klikMimo(e) {
		if (vybrano && !obal?.contains(e.target)) vybrano = null;
	}
</script>

<svelte:window onclick={klikMimo} />

<div class="sit-graf" bind:this={obal}>
	<div class="hlava value-mono">
		<span class="label-tech">{cteni ? usek(cteni) : 'za posledních 24 h'}</span>
		<span class="down">↓ {fmtObjem(cteni?.rx ?? soucet.rx)}</span>
		<span class="up">↑ {fmtObjem(cteni?.tx ?? soucet.tx)}</span>
	</div>
	<LiveChart
		{ts}
		values={rx}
		values2={tx}
		{osa}
		{ted}
		mode="net"
		sloupce
		vyska={190}
		yMin={64 * 1024}
		mereno_od={od}
		labels={['staženo', 'odesláno']}
		pinned={vybrano ? (vybrano.od + vybrano.do) / 2 : null}
		popisZamku={vybrano ? usek(vybrano) : null}
		onhover={(h) => (hover = h)}
		onpin={(_t, s) => (vybrano = s)}
	/>

	<h3 class="label-tech">
		{#if vybrano}
			// přenosy {usek(vybrano)}
		{:else}
			<i class="zive"></i> právě přenáší
		{/if}
	</h3>
	<div class="cile" style:min-height="{nejvyssi}px">
		<div bind:clientHeight={vyskaCilu}>
		{#if chyba}
			<p class="dim">Historii přenosů nejde načíst: {chyba}</p>
		{:else if cile.length}
			<table>
				<thead>
					<tr><th>Server</th><th>Adresa</th><th>Služba</th><th class="c">Staženo</th><th class="c">Odesláno</th></tr>
				</thead>
				<tbody>
					{#each cile as c (c.adresa + ':' + c.port)}
						<tr>
							<td class="host">
								{#if c.jmeno}{c.jmeno}{:else}
									<span class="dim">{c.adresa ? 'jméno neznáme' : 'ostatní drobné přenosy'}</span>
								{/if}
							</td>
							<td class="value-mono">{c.adresa || '—'}</td>
							<td>{sluzbaPortu(c.port)}</td>
							<td class="c value-mono down">{c.rx ? fmtObjem(c.rx) : '—'}</td>
							<td class="c value-mono up">{c.tx ? fmtObjem(c.tx) : '—'}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		{:else if nacteno}
			<p class="dim">{vybrano ? 'V tomhle úseku nic nepřenášel.' : 'Teď nic nestahuje ani neposílá.'}</p>
		{/if}
		</div>
	</div>
</div>

<style>
	.hlava {
		display: flex;
		align-items: baseline;
		gap: 0.9rem;
		font-size: var(--fs-sm);
	}
	.down {
		color: var(--net-down);
	}
	.up {
		color: var(--net-up);
	}
	.dim {
		color: var(--text-dim);
	}
	h3 {
		margin: 14px 0 6px;
		font-weight: 500;
		display: flex;
		align-items: center;
		gap: 7px;
	}
	.zive {
		width: 7px;
		height: 7px;
		border-radius: 50%;
		background: var(--ok);
		box-shadow: var(--glow-ok);
	}
	.cile {
		font-size: var(--fs-md);
	}
	.cile p {
		margin: 0;
	}
	table {
		width: 100%;
		border-collapse: collapse;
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
	}
	td {
		padding: 4px 10px 4px 0;
		border-bottom: 1px solid var(--border);
		vertical-align: top;
	}
	td.value-mono {
		font-size: var(--fs-sm);
	}
	.host {
		word-break: break-all;
	}
	.c {
		text-align: right;
		white-space: nowrap;
	}
</style>
