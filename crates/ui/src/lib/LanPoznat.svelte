<script>
	// Lokální síť → najít vypnutím: uživatel jedno zařízení vypne
	// a Winsent řekne, které přestalo odpovídat. Jen se ptá, kdo tu je.
	import { onMount } from 'svelte';
	import { invoke } from '@tauri-apps/api/core';
	import { ArrowLeft, Pencil } from 'lucide-svelte';
	import LanIkona from '$lib/LanIkona.svelte';
	import { rozbal } from '$lib/rozbal.js';
	import { jmenoZarizeni, kPoznani } from '$lib/lan.js';

	let { zarizeni, onzpet, onnalezeno } = $props();

	// Kdo tu byl na začátku; nově příchozí sem nepatří.
	// svelte-ignore state_referenced_locally
	const kdo = zarizeni.filter((z) => z.online && !z.ja && !z.brana);
	/// id → { ping, kol, chybi, pryc, vratilo }
	let stav = $state.raw(new Map());
	let kol = $state(0);
	let chyba = $state('');

	// Dvě kola za sebou: telefon ve spánku jeden dotaz občas prospí.
	const PRYC_PO = 2;

	onMount(() => {
		let zije = true;
		let t;
		const kolo = async () => {
			if (!document.hidden && kdo.length) {
				try {
					const r = await invoke('lan_ozyva', { ips: kdo.map((z) => z.ip) });
					if (!zije) return;
					stav = new Map(kdo.map((z, i) => [z.id, posud(stav.get(z.id), r[i])]));
					kol++;
					chyba = '';
				} catch (e) {
					if (zije) chyba = String(e);
				}
			}
			if (zije) t = setTimeout(kolo, 1500);
		};
		kolo();
		return () => {
			zije = false;
			clearTimeout(t);
		};
	});

	function posud(p, [ping, arp]) {
		p ??= { ping: false, byl: false, chybi: 0, pryc: false, vratilo: false };
		// Kdo na ping jednou odpověděl, pozná se podle něj; ARP si Windows
		// chvíli pamatuje i po vypnutí.
		const tu = p.ping ? ping : arp;
		const chybi = tu ? 0 : p.chybi + 1;
		return {
			ping: p.ping || ping,
			byl: p.byl || tu,
			chybi,
			pryc: p.byl && chybi >= PRYC_PO,
			vratilo: p.vratilo || (p.pryc && tu)
		};
	}

	const zmizela = $derived(
		kdo
			.filter((z) => stav.get(z.id)?.pryc || stav.get(z.id)?.vratilo)
			.toSorted((a, b) => stav.get(b.id).vratilo - stav.get(a.id).vratilo || kPoznani(b) - kPoznani(a))
	);
	const jsou = $derived(
		kdo.filter((z) => stav.get(z.id)?.byl && !zmizela.includes(z)).toSorted((a, b) => kPoznani(b) - kPoznani(a))
	);
</script>

<header>
	<button class="zpet" aria-label="Zpět na seznam" onclick={onzpet}><ArrowLeft size={16} /></button>
	<h2>Najít vypnutím</h2>
</header>

<div class="telo">
	<p>Vypni jedno zařízení ze zásuvky, nebo na něm vypni Wi-Fi. Do půl minuty tu uvidíš, které to je.</p>
	{#if chyba}<p class="chyba">{chyba}</p>{/if}

	{#if kol < 2}
		<p class="dim">Zjišťuju, kdo odpovídá…</p>
	{:else}
		{#each zmizela as z (z.id)}
			{@const s = stav.get(z.id)}
			<div class="nalez" transition:rozbal>
				<LanIkona druh={z.druh} size={22} />
				<span class="hl">
					<b>{jmenoZarizeni(z)}</b>
					<span class="dim"><span class="value-mono">{z.ip}</span> · {s.pryc ? 'přestalo odpovídat' : 'zmizelo a vrátilo se'}</span>
				</span>
				<button class="to" onclick={() => onnalezeno(z.id)}><Pencil size={13} /> Je to ono</button>
			</div>
		{:else}
			<p class="ceka"><i></i> Čekám, až něco zmizí…</p>
		{/each}
		{#if zmizela.length > 1}
			<p class="dim">Je jich víc? Zařízení zase zapni. To, které se vrátí, je ono.</p>
		{/if}
		<h3 class="label-tech"><span>// odpovídá</span><span>{jsou.length}</span></h3>
		<ul>
			{#each jsou as z (z.id)}
				<li class:mlci={stav.get(z.id).chybi}>
					<LanIkona druh={z.druh} size={16} />
					<span class="jm">{jmenoZarizeni(z)}</span>
					<span class="value-mono dim">{z.ip}</span>
				</li>
			{/each}
		</ul>
	{/if}
</div>

<style>
	header {
		display: flex;
		align-items: center;
		gap: 8px;
		margin: 0 14px 10px 0;
	}
	h2 {
		margin: 0;
		font-size: 1rem;
		font-weight: 600;
	}
	.zpet {
		display: inline-grid;
		place-items: center;
		padding: 3px;
		border: 0;
		border-radius: var(--radius-sm);
		background: none;
		color: var(--text-dim);
		cursor: pointer;
	}
	.zpet:hover {
		color: var(--text);
		background: var(--surface-hover);
	}
	.telo {
		flex: 1;
		min-height: 0;
		overflow-y: auto;
		padding: 0 14px 14px 0;
	}
	p {
		margin: 0 0 12px;
		font-size: var(--fs-md);
	}
	.dim {
		color: var(--text-dim);
		font-size: var(--fs-sm);
	}
	.chyba {
		color: var(--danger);
	}
	.ceka {
		display: flex;
		align-items: center;
		gap: 9px;
		padding: 13px 14px;
		border: 1px dashed var(--border-strong);
		border-radius: var(--radius);
		color: var(--text-dim);
	}
	.ceka i {
		width: 8px;
		height: 8px;
		border-radius: 50%;
		background: var(--ok);
		animation: dych 1.6s ease-in-out infinite;
	}
	@keyframes dych {
		50% {
			opacity: 0.25;
		}
	}
	.nalez {
		display: flex;
		align-items: center;
		gap: 12px;
		margin-bottom: 8px;
		padding: 11px 12px;
		border: 1px solid rgba(255, 255, 255, 0.45);
		border-radius: var(--radius);
		background: var(--surface-hover);
	}
	.hl {
		display: flex;
		flex: 1;
		flex-direction: column;
		min-width: 0;
	}
	.hl b {
		font-weight: 600;
		font-size: var(--fs-md);
	}
	.to {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		padding: 5px 10px;
		border: 1px solid var(--border-strong);
		border-radius: var(--radius-sm);
		background: var(--raised);
		color: var(--text);
		font: inherit;
		font-size: var(--fs-sm);
		white-space: nowrap;
		cursor: pointer;
	}
	.to:hover {
		border-color: rgba(255, 255, 255, 0.5);
	}
	h3 {
		display: flex;
		justify-content: space-between;
		margin: 16px 0 4px;
		padding: 0 8px 4px;
		border-bottom: 1px solid var(--border);
		font-weight: 500;
	}
	ul {
		margin: 0;
		padding: 0;
		list-style: none;
	}
	li {
		display: flex;
		align-items: center;
		gap: 10px;
		padding: 5px 8px;
		font-size: var(--fs-sm);
	}
	li.mlci {
		color: var(--text-faint);
	}
	.jm {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
</style>
