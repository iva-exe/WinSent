<script>
	// Výpis jednoho běhu z Dev tools (příkaz, výstup, kód) v historii.
	// Vypadá jako konzole, jen se do něj nepíše; chybové řádky označil
	// hostitel. Čte se až po rozkliknutí.
	import { onMount, tick } from 'svelte';
	import { invoke } from '@tauri-apps/api/core';
	import { dorovnej } from '$lib/rozbal.js';

	let { id } = $props();

	let radky = $state.raw(null);
	let chyba = $state('');
	let el = $state(null);

	// Výpis má až desítky tisíc řádků; tolik prvků by okno na vteřiny
	// zaseklo. Ukáže se začátek, konec a okolí první chyby — kvůli té se
	// výpis otevírá. Celý je v souboru ke stažení.
	const ZACATEK = 500;
	const KONEC = 1500;
	const KOLEM = 100;
	let ukaz = $derived.by(() => {
		if (!radky || radky.length <= ZACATEK + KONEC) return radky ?? [];
		const n = radky.length;
		const useky = [[0, ZACATEK]];
		const e = radky.findIndex((r) => r.chyba);
		if (e >= ZACATEK && e < n - KONEC) useky.push([Math.max(ZACATEK, e - KOLEM), Math.min(n - KONEC, e + KOLEM)]);
		useky.push([n - KONEC, n]);
		const out = [];
		let konec = 0;
		for (const [a, b] of useky) {
			if (a > konec) {
				out.push({
					stream: 'sys',
					line: `… vynecháno ${(a - konec).toLocaleString('cs-CZ')} řádků — celý výpis je ve „Stáhnout záznam“ …`,
					chyba: false
				});
			}
			out.push(...radky.slice(a, b));
			konec = b;
		}
		return out;
	});

	onMount(async () => {
		try {
			const r = await invoke('query_devtool_log', { id });
			const vyska = el?.offsetHeight ?? 0;
			radky = r;
			await tick();
			if (el) dorovnej(el, vyska);
			// Rovnou na první chybu — kvůli ní se výpis otevírá.
			const e = el?.querySelector('.err');
			if (e) el.scrollTop = e.offsetTop - el.offsetTop - 40;
		} catch (e) {
			chyba = String(e);
		}
	});
</script>

<div class="out" bind:this={el}>
	{#if chyba}
		<div class="err">{chyba}</div>
	{:else if !radky}
		<div class="sys">čtu výpis…</div>
	{:else}
		{#each ukaz as r, n (n)}
			<div class={r.stream} class:err={r.chyba}>{r.line || ' '}</div>
		{/each}
	{/if}
</div>

<style>
	.out {
		max-height: 340px;
		overflow: auto;
		margin-top: 6px;
		padding: 8px 12px;
		border: 1px solid var(--border-strong);
		border-radius: var(--radius-sm);
		background: color-mix(in srgb, var(--bg) 35%, transparent);
		font-family: var(--font-mono);
		font-size: var(--fs-xs);
		line-height: 1.5;
		color: var(--text-dim);
		user-select: text;
	}
	.out > div {
		white-space: pre-wrap;
		word-break: break-word;
	}
	.out > .cmd {
		color: var(--text);
	}
	.out > .cmd::before {
		content: '❯ ';
		color: var(--accent);
	}
	.out > .sys {
		color: var(--text-faint);
	}
	.out > .err {
		color: var(--danger);
		background: color-mix(in srgb, var(--danger) 9%, transparent);
		box-shadow: -3px 0 0 var(--danger);
	}
</style>
