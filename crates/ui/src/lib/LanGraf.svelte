<script>
	// Lokální síť → zařízení: kolik si s ním tenhle počítač za 24 h
	// vyměnil a které aplikace to byly. Klik na sloupec vybere úsek.
	import { untrack } from 'svelte';
	import { invoke } from '@tauri-apps/api/core';
	import LiveChart from '$lib/LiveChart.svelte';
	import AppIcon from '$lib/AppIcon.svelte';
	import { Osa } from '$lib/osa.svelte.js';
	import { fmtObjem } from '$lib/barvy.js';

	const props = $props();
	// Adresy přicházejí s každým načtením v novém poli.
	const klic = $derived(props.adresy.join('|'));

	const DEN = 86400;
	const osa = new Osa(DEN);
	const now = () => Math.floor(Date.now() / 1000);
	let data = $state.raw(null);
	let ted = $state(now());
	let hover = $state(null);
	let vybrano = $state(null);
	let usekAplikace = $state.raw(null);
	let chyba = $state('');

	async function nacti() {
		if (document.hidden) return;
		const k = klic;
		const t = now();
		try {
			const r = await invoke('query_net_adresy', { adresy: k.split('|'), from: t - DEN, to: t });
			if (k !== klic) return;
			data = r;
			ted = t;
			chyba = '';
			for (const a of r.aplikace) props.nacti(a.identity_key);
		} catch (e) {
			chyba = String(e);
		}
	}
	$effect(() => {
		klic;
		untrack(() => {
			data = null;
			vybrano = null;
			nacti();
		});
		const t = setInterval(nacti, 10_000);
		document.addEventListener('visibilitychange', nacti);
		return () => {
			clearInterval(t);
			document.removeEventListener('visibilitychange', nacti);
		};
	});
	$effect(() => {
		const v = vybrano;
		usekAplikace = null;
		if (!v) return;
		invoke('query_net_adresy', { adresy: untrack(() => klic).split('|'), from: v.od, to: v.do - 1 })
			.then((r) => {
				if (vybrano === v) usekAplikace = r.aplikace;
			})
			.catch((e) => (chyba = String(e)));
	});

	const ts = $derived(data?.body.map((b) => b[0]) ?? []);
	const rx = $derived(data?.body.map((b) => b[1]) ?? []);
	const tx = $derived(data?.body.map((b) => b[2]) ?? []);
	const cteni = $derived(
		vybrano ?? hover ?? { rx: rx.reduce((a, b) => a + b, 0), tx: tx.reduce((a, b) => a + b, 0) }
	);
	const aplikace = $derived((vybrano ? usekAplikace : data?.aplikace) ?? []);
	const cas = (t) => new Date(t * 1000).toLocaleTimeString('cs-CZ', { hour: '2-digit', minute: '2-digit' });
	const usek = (s) => `${cas(s.od)}–${cas(s.do)}`;

	// Výběr úseku ruší druhý klik na tentýž sloupec i klik mimo graf.
	let obal;
	function klikMimo(e) {
		if (vybrano && !obal?.contains(e.target)) vybrano = null;
	}
</script>

<svelte:window onclick={klikMimo} />

<div class="lan-graf" bind:this={obal}>
{#if chyba}
	<p class="dim">Historii nejde načíst: {chyba}</p>
{:else if data && !ts.length}
	<p class="dim">Za posledních 24 h nic.</p>
{:else if data}
	<div class="hlava value-mono">
		<span class="label-tech">{cteni.od ? usek(cteni) : 'za posledních 24 h'}</span>
		<span class="down">↓ {fmtObjem(cteni.rx ?? 0)}</span>
		<span class="up">↑ {fmtObjem(cteni.tx ?? 0)}</span>
	</div>
	<LiveChart
		{ts}
		values={rx}
		values2={tx}
		{osa}
		{ted}
		mode="net"
		sloupce
		vyska={130}
		yMin={64 * 1024}
		mereno_od={data.od || null}
		labels={['staženo', 'odesláno']}
		pinned={vybrano ? (vybrano.od + vybrano.do) / 2 : null}
		popisZamku={vybrano ? usek(vybrano) : null}
		onhover={(h) => (hover = h)}
		onpin={(_t, s) => (vybrano = vybrano?.od === s?.od ? null : s)}
	/>
	<ul>
		{#each aplikace.slice(0, 12) as a (a.identity_key)}
			<li>
				<button title="Ukázat v seznamu" onclick={() => props.onaplikace(a.identity_key)}>
					<AppIcon
						src={props.ikony[a.identity_key]}
						name={a.app_name}
						size={16}
						klic={a.identity_key}
						zaloha={!!props.bezIkony[a.identity_key]}
					/>
					<span class="jm">{a.app_name}</span>
					<span class="value-mono down">↓ {fmtObjem(a.rx)}</span>
					<span class="value-mono up">↑ {fmtObjem(a.tx)}</span>
				</button>
			</li>
		{/each}
	</ul>
{/if}
</div>

<style>
	.hlava {
		display: flex;
		align-items: baseline;
		gap: 0.8rem;
		font-size: var(--fs-xs);
	}
	.down {
		color: var(--net-down);
	}
	.up {
		color: var(--net-up);
	}
	.dim {
		margin: 0;
		font-size: var(--fs-sm);
		color: var(--text-dim);
	}
	ul {
		list-style: none;
		margin: 6px 0 0;
		padding: 0;
	}
	li button {
		display: flex;
		align-items: center;
		gap: 8px;
		width: 100%;
		padding: 4px 6px;
		margin: 0 -6px;
		border: 0;
		border-radius: var(--radius-sm);
		background: none;
		color: var(--text);
		font: inherit;
		font-size: var(--fs-sm);
		text-align: left;
		cursor: pointer;
	}
	li button:hover {
		background: var(--surface-hover);
	}
	li .value-mono {
		font-size: var(--fs-xs);
	}
	.jm {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
</style>
