<script>
	// Ikona vývojářského nástroje: z jeho spustitelného souboru (hostitel
	// ji vytáhne z PE zdrojů), jinak ikona kategorie z lucide. Monogram
	// jako u aplikací by tu klamal — „N" u npm i Ninja vypadá stejně.
	import { ikonyNastroju, chciIkonuNastroje, IKONA_KATEGORIE, KATEGORIE_NASTROJE } from '$lib/devdata.svelte.js';

	let { toolId = '', kategorie = '', size = 18 } = $props();

	$effect(() => {
		if (toolId) chciIkonuNastroje(toolId);
	});

	let src = $derived(toolId ? ikonyNastroju[toolId] : null);
	let Zalozni = $derived(IKONA_KATEGORIE[kategorie || KATEGORIE_NASTROJE[toolId]] ?? IKONA_KATEGORIE.ost);
</script>

{#if src}
	<img class="di" style:width="{size}px" style:height="{size}px" {src} alt="" />
{:else}
	<span class="di fb" style:width="{size}px" style:height="{size}px" aria-hidden="true">
		<Zalozni size={Math.round(size * 0.72)} />
	</span>
{/if}

<style>
	.di {
		flex: none;
		border-radius: 3px;
		display: inline-grid;
		place-items: center;
	}
	.fb {
		color: var(--text-dim);
		background: var(--surface);
		box-shadow: inset 0 0 0 1px var(--border);
	}
</style>
