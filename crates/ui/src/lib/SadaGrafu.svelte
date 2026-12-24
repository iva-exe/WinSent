<script>
	// Víc nízkých grafů pod sebou se společnou osou: posun a přiblížení
	// v jednom platí pro všechny a přes celou sadu jde jedna čára kurzoru
	// i jeden zámek času. Používá ji Přehled v Tasks a Náhled procesů
	// v Programs.
	//
	// `grafy` = [{ id, nazev, mode, ts, values, values2, popisky, yMin }];
	// mode 'net' má dvě řady, 'temp' je ve °C, ostatní jsou procenta.
	import LiveChart from '$lib/LiveChart.svelte';
	import { barvaTermoText, cislo, colorForLoad, fmtBps } from '$lib/barvy.js';

	let {
		grafy = [],
		osa,
		ted = null,
		pinned = null,
		markers = [],
		vyska = 112,
		onhover = () => {},
		onpin = () => {},
		onmarker = () => {},
		// Co patří pod společnou osu (sekce).
		dole = null
	} = $props();

	let obal;
	// Poloha myši v pixelech od levého okraje kreslicí plochy. Drží se
	// poloha, ne čas: pod nehybnou myší se živá data posouvají.
	let mysX = $state(null);

	const konec = $derived(osa.konec ?? ted);
	const casV = (x) => konec - osa.span + (x / osa.sirka) * osa.span;
	const hoverT = $derived(
		mysX == null || konec == null || !osa.sirka ? null : Math.round(casV(mysX))
	);
	$effect(() => onhover(hoverT == null ? null : { t: hoverT }));

	const zamekX = $derived.by(() => {
		if (pinned == null || konec == null || !osa.sirka) return null;
		const x = ((pinned - konec + osa.span) / osa.span) * osa.sirka;
		return x < 0 || x > osa.sirka ? null : x;
	});

	function pohyb(e) {
		const x = e.clientX - obal.getBoundingClientRect().left - osa.levo;
		mysX = x >= 0 && x <= osa.sirka ? x : null;
	}

	/// Index bodu nejblíž času t; dál než půldruhé minuty = nic tam není.
	function index(ts, t) {
		if (!ts.length) return -1;
		if (t == null) t = ted ?? ts[ts.length - 1];
		let lo = 0;
		let hi = ts.length - 1;
		while (lo < hi) {
			const m = (lo + hi) >> 1;
			if (ts[m] < t) lo = m + 1;
			else hi = m;
		}
		if (lo > 0 && Math.abs(ts[lo - 1] - t) < Math.abs(ts[lo] - t)) lo--;
		return Math.abs(ts[lo] - t) <= 90 ? lo : -1;
	}

	const cteni = $derived(
		grafy.map((g) => {
			const i = index(g.ts, pinned ?? hoverT);
			return { a: g.values[i] ?? null, b: g.values2?.[i] ?? null };
		})
	);
	const pct = (v) => (v == null ? '—' : `${cislo(v, 1)} %`);
	const cas = (t) => new Date(t * 1000).toLocaleTimeString('cs-CZ');
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
	class="sada"
	bind:this={obal}
	onpointermove={pohyb}
	onpointerleave={() => (mysX = null)}
>
	{#each grafy as g, i (g.id)}
		{@const posledni = i === grafy.length - 1}
		<div class="pas">
			<div class="popis label-tech" style:padding-left="{osa.levo}px">
				<b>{g.nazev}</b>
				{#if g.mode === 'net'}
					<span class="down">{g.popisky?.[0] ?? '↓'} {fmtBps(cteni[i].a)}</span>
					<span class="up">{g.popisky?.[1] ?? '↑'} {fmtBps(cteni[i].b)}</span>
				{:else if g.mode === 'temp'}
					<span style:color={barvaTermoText(cteni[i].a)}>
						{cteni[i].a == null ? '—' : `${cislo(cteni[i].a)} °C`}
					</span>
				{:else}
					<span style:color={cteni[i].a == null ? null : colorForLoad(cteni[i].a)}>
						{pct(cteni[i].a)}
					</span>
				{/if}
			</div>
			<LiveChart
				ts={g.ts}
				values={g.values}
				values2={g.values2 ?? null}
				mode={g.mode}
				yMin={g.yMin}
				{osa}
				{ted}
				{pinned}
				{markers}
				vSade
				casovaOsa={posledni}
				vyska={posledni ? vyska + 32 : vyska}
				{onpin}
				{onmarker}
			/>
		</div>
	{/each}
	{@render dole?.()}

	{#if mysX != null}
		<i class="kurzor" style:left="{osa.levo + mysX}px"></i>
	{/if}
	{#if zamekX != null}
		<i class="kurzor zamek" style:left="{osa.levo + zamekX}px"></i>
		<span class="cas" class:vlevo={zamekX > osa.sirka - 90} style:left="{osa.levo + zamekX}px">
			⌖ {cas(pinned)}
		</span>
	{/if}
</div>

<style>
	.sada {
		position: relative;
	}
	.pas {
		position: relative;
	}
	.pas + .pas {
		margin-top: 10px;
	}
	.popis {
		display: flex;
		gap: 0.7rem;
		line-height: 18px;
		font-variant-numeric: tabular-nums;
		text-transform: none;
		letter-spacing: 0.02em;
	}
	.popis b {
		color: var(--text);
		font-weight: 500;
	}
	.down {
		color: var(--net-down);
	}
	.up {
		color: var(--net-up);
	}
	.kurzor {
		position: absolute;
		top: 0;
		bottom: 0;
		width: 0;
		border-left: 1px dashed rgba(255, 255, 255, 0.4);
		pointer-events: none;
	}
	.kurzor.zamek {
		border-left: 1px solid rgba(255, 255, 255, 0.55);
	}
	.cas {
		position: absolute;
		top: 4px;
		z-index: 2;
		transform: translateX(6px);
		padding: 2px 6px;
		border: 1px solid var(--border-strong);
		border-radius: var(--radius-sm);
		background: rgba(20, 21, 26, 0.92);
		font-family: var(--font-mono);
		font-size: var(--fs-3xs);
		white-space: nowrap;
		pointer-events: none;
	}
	.cas.vlevo {
		transform: translateX(calc(-100% - 6px));
	}
</style>
