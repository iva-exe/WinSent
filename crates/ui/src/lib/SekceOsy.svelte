<script>
	// Pruh pod časovou osou: ikona a název programu, který v tu chvíli
	// nejvíc zatěžoval systém, nebo tu jeho část, kterou graf ukazuje. Hranice sekcí jdou čárkovaně přes celý
	// graf, takže je vidět bez klikání.
	//
	// Patří do společného obalu s grafem (position: relative) hned za něj;
	// polohu kreslicí plochy bere ze sdílené osy.
	import AppIcon from '$lib/AppIcon.svelte';
	import { hezkyKrok, sestavSekce } from '$lib/sekce.js';
	import { cislo, fmtBps } from '$lib/barvy.js';

	// `co` = co program zatěžoval (do popisku), `bajty` = hodnota je B/s.
	let { osa, body = [], ted = null, ikony = {}, co = 'systém', bajty = false } = $props();

	// Užší sekce by neunesla ani ikonu; střídání kratší než tohle se
	// sloučí a ukáže až po přiblížení.
	const MIN_PX = 54;
	const JMENO_PX = 74;

	const sekce = $derived.by(() => {
		if (!osa.sirka || ted == null) return [];
		const b = osa.konec ?? ted;
		const a = b - osa.span;
		const krok = hezkyKrok((osa.span * MIN_PX) / osa.sirka);
		const px = (t) => osa.levo + ((t - a) / osa.span) * osa.sirka;
		const s = sestavSekce(body, a, b, krok);
		return s.map((x, i) => ({
			...x,
			x: px(x.od),
			w: px(x.do) - px(x.od),
			vlevo: x.od > a + 0.5,
			// Pravou hranici kreslí sousední sekce; vlastní má jen před dírou.
			vpravo: x.do < b - 0.5 && s[i + 1]?.od !== x.do
		}));
	});
	const cas = (t) => new Date(t * 1000).toLocaleTimeString('cs-CZ');
</script>

<div class="pruh" aria-hidden={!sekce.length}>
	{#each sekce as s (s.key + Math.round(s.od))}
		{#if s.vlevo}<i class="cara" style:left="{s.x}px"></i>{/if}
		{#if s.vpravo}<i class="cara" style:left="{s.x + s.w}px"></i>{/if}
		<span
			class="kdo"
			style:left="{s.x}px"
			style:width="{s.w}px"
			title={`${s.name} — nejvíc zatěžoval ${co} ${cas(s.od)}–${cas(s.do)} (průměr ${bajty ? fmtBps(s.sys) : cislo(s.sys, 1) + ' %'})`}
		>
			{#if s.w >= 20}<AppIcon src={ikony[s.key]} name={s.name} size={16} />{/if}
			{#if s.w >= JMENO_PX}<b>{s.name}</b>{/if}
		</span>
	{/each}
</div>

<style>
	.pruh {
		height: 26px;
	}
	.cara {
		position: absolute;
		top: 8px;
		bottom: 0;
		width: 0;
		border-left: 1px dashed rgba(255, 255, 255, 0.2);
		pointer-events: none;
	}
	.kdo {
		position: absolute;
		bottom: 0;
		height: 24px;
		display: flex;
		align-items: center;
		justify-content: center;
		gap: 5px;
		padding: 0 5px;
		overflow: hidden;
	}
	.kdo b {
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-weight: 400;
		font-size: var(--fs-xs);
		color: var(--text-dim);
	}
</style>
