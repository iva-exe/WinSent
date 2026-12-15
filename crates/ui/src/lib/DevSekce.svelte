<script module>
	// Zavřené sekce detailů Dev tools (id sekce → zavřená). Jedna paměť
	// pro všechny záložky; pamatuje se v localStorage.
	const KLIC = 'winsent.devsekce.zavrene';
	let zavrene = null;

	function nacti() {
		if (zavrene) return zavrene;
		try {
			const v = JSON.parse(localStorage.getItem(KLIC) ?? '[]');
			zavrene = new Set(Array.isArray(v) ? v.filter((x) => typeof x === 'string') : []);
		} catch {
			zavrene = new Set();
		}
		return zavrene;
	}

	function uloz() {
		try {
			// Strop, ať se paměť zavřených sekcí (projekt × sekce) nerozroste.
			localStorage.setItem(KLIC, JSON.stringify([...zavrene].slice(-300)));
		} catch {
			/* jen se nezapamatuje */
		}
	}
</script>

<script>
	// Sekce detailu (Nástroje, Projekty, Knihovny, Systémové knihovny):
	// karta s výraznou hlavičkou a šipkou, která sekci sbalí a rozbalí.
	// Stav se pamatuje podle `id`. Obsah zavřené sekce se nevykresluje.
	import { untrack } from 'svelte';
	import { ChevronRight } from 'lucide-svelte';
	import { rozbal } from '$lib/rozbal.js';

	let { id, title, count = null, sub = '', akce = null, children } = $props();

	// Počáteční stav hned, ne až v efektu: zavřená sekce by jinak obsah
	// jednou vykreslila (a jeho efekty by se ptaly hostitele) a hned zahodila.
	let zavreno = $state(nacti().has(untrack(() => id)));
	// Jen při změně `id` (jiný projekt / nástroj).
	$effect(() => {
		const z = nacti().has(id);
		if (z !== untrack(() => zavreno)) zavreno = z;
	});

	function prepnout() {
		const z = nacti();
		zavreno = !zavreno;
		if (zavreno) z.add(id);
		else z.delete(id);
		uloz();
	}
</script>

<section class="sek" class:zavrena={zavreno}>
	<header class="sek-h">
		<button class="sek-t" aria-expanded={!zavreno} onclick={prepnout} title={zavreno ? 'Rozbalit' : 'Sbalit'}>
			<span class="sek-chev"><ChevronRight size={14} /></span>
			<span class="sek-title">{title}</span>
			{#if count != null}<span class="sek-n">{count}</span>{/if}
			{#if sub}<span class="sek-sub">{sub}</span>{/if}
		</button>
		{#if akce}<span class="sek-akce">{@render akce()}</span>{/if}
	</header>
	{#if !zavreno}
		<div class="sek-body" transition:rozbal>{@render children?.()}</div>
	{/if}
</section>

<style>
	.sek {
		margin: 0 0 10px;
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		background: color-mix(in srgb, var(--panel) 55%, transparent);
	}
	.sek-h {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 4px 8px 4px 4px;
		border-bottom: 1px solid var(--border);
		background: color-mix(in srgb, var(--surface-hover) 45%, transparent);
		border-radius: var(--radius-sm) var(--radius-sm) 0 0;
	}
	.zavrena .sek-h {
		border-bottom-color: transparent;
		border-radius: var(--radius-sm);
	}
	.sek-t {
		flex: 1;
		min-width: 0;
		display: flex;
		align-items: baseline;
		gap: 8px;
		background: none;
		border: none;
		padding: 3px 4px;
		color: var(--text);
		font: inherit;
		text-align: left;
		cursor: pointer;
	}
	.sek-chev {
		align-self: center;
		display: inline-grid;
		place-items: center;
		color: var(--text-faint);
		transform: rotate(90deg);
		transition: transform 0.15s ease;
	}
	.zavrena .sek-chev {
		transform: rotate(0deg);
	}
	.sek-t:hover .sek-chev {
		color: var(--accent);
	}
	.sek-title {
		font-size: var(--fs-md);
		font-weight: 600;
		letter-spacing: 0.02em;
		white-space: nowrap;
	}
	.sek-n {
		font-family: var(--font-mono);
		font-size: var(--fs-xs);
		color: var(--text-faint);
	}
	.sek-sub {
		font-size: var(--fs-xs);
		color: var(--text-faint);
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.sek-akce {
		display: flex;
		align-items: center;
		gap: 6px;
		flex: none;
	}
	.sek-body {
		padding: 10px 12px;
	}
	@media (prefers-reduced-motion: reduce) {
		.sek-chev {
			transition: none;
		}
	}
</style>
