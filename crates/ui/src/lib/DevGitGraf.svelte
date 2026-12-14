<script>
	// Lineární graf historie gitu. Pruhy a čáry počítá hostitel
	// (devtools/projekty.rs, `rozloz_pruhy`); tady se jen kreslí: jeden
	// řádek = jeden commit, čáry vedou z řádku do dalšího. Dutý kroužek =
	// commit, jantarový kosočtverec = merge (důležitý bod historie),
	// čtverec = commit se štítkem, čárkovaný kroužek nahoře = neuložené
	// změny v pracovní složce.
	import { Tag } from 'lucide-svelte';
	import { fmtPred, fmtDatum } from '$lib/devdata.svelte.js';
	import { openMenu, akceKopirovat } from '$lib/itemmenu.svelte.js';

	const menuCommitu = (e, r) =>
		openMenu(e, {
			title: r.short,
			subtitle: r.subject,
			hledat: [r.subject],
			items: [akceKopirovat(r.hash, 'Kopírovat hash'), akceKopirovat(r.subject, 'Kopírovat zprávu')]
		});

	let { rows = [], lanes = 1, head = null, zmeny = '' } = $props();

	const H = 28;
	const W = 16;
	const X0 = 11;
	// Poloměr uzlu a mezera mezi uzlem a čárou: čára končí kousek před
	// obrysem tvaru, ať je tvar vidět celý a nesplývá s čárami.
	const R = 5.5;
	const MEZERA = 3;
	const ODSTUP = R + MEZERA;
	// Kolem HEAD je ještě kroužek — čára končí až před ním.
	const odstup = (row) => (row?.hash && row.hash === head ? R + 3.5 + 2.5 : ODSTUP);
	// Barvy pruhů: nejdřív ty z tématu (síť, ok, varování), pak pár
	// dalších stejně syté — v tmavém tématu musí být od sebe poznat.
	const BARVY = [
		'var(--net-down)',
		'var(--net-up)',
		'var(--ok)',
		'var(--warn)',
		'#f472b6',
		'#2dd4bf',
		'#facc15',
		'#fb923c'
	];
	const barva = (i) => BARVY[i % BARVY.length];
	// Merge = důležitý bod: vždy jantarová z tématu, ať je v grafu vidět.
	const MERGE = 'var(--warn)';
	const x = (l) => X0 + l * W;
	const y = (r) => r * H + H / 2;

	let sirka = $derived(X0 * 2 + Math.max(0, lanes - 1) * W);
	let vyska = $derived(rows.length * H);

	// Úsečka z řádku r do r+1. Zkracuje se jen na konci, kde v tom pruhu
	// opravdu leží uzel — čára, která řádkem jen prochází, zůstane
	// souvislá.
	function cesta(r, c) {
		const x1 = x(c.from);
		const x2 = x(c.to);
		const y1 = y(r) + (rows[r]?.lane === c.from ? odstup(rows[r]) : 0);
		const y2 = y(r + 1) - (rows[r + 1]?.lane === c.to ? odstup(rows[r + 1]) : 0);
		if (x1 === x2) return `M${x1} ${y1}V${y2}`;
		// Svislé tečny na obou koncích: oblouk vychází z uzlu a do uzlu
		// vstupuje rovně, jako ve větvích gitu v editorech.
		const m = (y(r) + y(r + 1)) / 2;
		return `M${x1} ${y1}C${x1} ${m} ${x2} ${m} ${x2} ${y2}`;
	}

	const klic = (r) => r.hash || 'worktree';
</script>

<div class="graf" style:--rh="{H}px">
	<svg width={sirka} height={vyska} class="g-svg" aria-hidden="true">
		{#each rows as r, i (klic(r))}
			{#each r.lines as c, j (j)}
				<path d={cesta(i, c)} style:stroke={barva(c.color)} class:dash={r.kind === 'worktree'} />
			{/each}
		{/each}
		{#each rows as r, i (klic(r))}
			{@const cx = x(r.lane)}
			{@const cy = y(i)}
			{@const b = barva(r.lane)}
			{#if r.hash && r.hash === head}
				<circle class="ring" {cx} {cy} r={R + 3.5} style:stroke={b} />
			{/if}
			{#if r.kind === 'worktree'}
				<circle class="wt" {cx} {cy} r={R} style:stroke={b} />
			{:else if r.kind === 'merge'}
				<rect
					class="uzel merge"
					x={cx - 4.6}
					y={cy - 4.6}
					width="9.2"
					height="9.2"
					transform="rotate(45 {cx} {cy})"
					style:fill={MERGE}
					style:stroke={MERGE}
				/>
			{:else if r.kind === 'tag'}
				<rect class="uzel" x={cx - R} y={cy - R} width={R * 2} height={R * 2} rx="2" style:fill={b} style:stroke={b} />
			{:else}
				<circle class="dut" {cx} {cy} r={R - 0.8} style:stroke={b} />
			{/if}
		{/each}
	</svg>
	<ol class="g-rows" style:padding-left="{sirka + 6}px">
		{#each rows as r (klic(r))}
			{#if r.kind === 'worktree'}
				<li class="g-row">
					<span class="g-wt">Neuložené změny</span>
					{#if zmeny}<span class="g-meta">{zmeny}</span>{/if}
				</li>
			{:else}
				<li class="g-row" title="{r.subject}&#10;{r.author} · {fmtDatum(r.ts)} · {r.short}" oncontextmenu={(e) => menuCommitu(e, r)}>
					{#each r.refs as ref, n (n)}
						<span class="ref {ref.kind}" style:--c={barva(r.lane)}>
							{#if ref.kind === 'tag'}<Tag size={10} />{/if}{ref.name}
						</span>
					{/each}
					<span class="g-subj">{r.subject}</span>
					<span class="g-meta g-auth">{r.author}</span>
					<span class="g-meta g-time">{fmtPred(r.ts)}</span>
					<span class="g-hash">{r.short}</span>
				</li>
			{/if}
		{/each}
	</ol>
</div>

<style>
	.graf {
		position: relative;
		min-width: 0;
	}
	.g-svg {
		position: absolute;
		left: 0;
		top: 0;
		overflow: visible;
	}
	.g-svg path {
		fill: none;
		stroke-width: 1.8;
		stroke-linecap: round;
		opacity: 0.8;
	}
	.g-svg path.dash {
		stroke-dasharray: 3 3;
	}
	/* Plný tvar s obrysem stejné barvy a jemnou září — čáry ho nedotýkají
	   (končí před ním), takže tmavý okraj už není potřeba. */
	.uzel {
		stroke-width: 1.6;
		stroke-opacity: 0.55;
		paint-order: stroke;
		filter: drop-shadow(0 0 2px rgba(0, 0, 0, 0.6));
	}
	/* Běžný commit: jen obrys, střed v barvě pozadí. */
	.dut {
		fill: var(--bg);
		stroke-width: 2;
	}
	.uzel.merge {
		stroke-opacity: 0.7;
		filter: drop-shadow(0 0 3px color-mix(in srgb, var(--warn) 45%, transparent));
	}
	.wt {
		fill: none;
		stroke-width: 2;
		stroke-dasharray: 2.6 2;
	}
	.ring {
		fill: none;
		stroke-width: 1.6;
		opacity: 0.85;
	}
	.g-rows {
		list-style: none;
		margin: 0;
		padding-top: 0;
		padding-bottom: 0;
		padding-right: 0;
	}
	.g-row {
		height: var(--rh);
		display: flex;
		align-items: center;
		gap: 6px;
		min-width: 0;
		font-size: var(--fs-sm);
		border-bottom: 1px dashed color-mix(in srgb, var(--border) 60%, transparent);
	}
	.g-row:hover {
		background: var(--surface-hover);
	}
	.g-subj {
		flex: 1;
		min-width: 0;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		color: var(--text);
	}
	.g-wt {
		color: var(--warn);
		font-style: italic;
	}
	.g-meta {
		color: var(--text-faint);
		font-size: var(--fs-xs);
		white-space: nowrap;
	}
	.g-auth {
		max-width: 110px;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.g-time {
		min-width: 70px;
		text-align: right;
	}
	.g-hash {
		font-family: var(--font-mono);
		font-size: var(--fs-2xs);
		color: var(--text-faint);
		padding-right: 6px;
	}
	.ref {
		flex: none;
		display: inline-flex;
		align-items: center;
		gap: 3px;
		max-width: 150px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-family: var(--font-mono);
		font-size: var(--fs-3xs);
		padding: 1px 6px;
		border-radius: 999px;
		border: 1px solid color-mix(in srgb, var(--c) 55%, transparent);
		color: var(--c);
		background: color-mix(in srgb, var(--c) 10%, transparent);
	}
	.ref.head {
		color: var(--bg);
		background: var(--accent);
		border-color: var(--accent);
		font-weight: 600;
	}
	.ref.remote {
		color: var(--text-dim);
		border-color: var(--border-strong);
		background: none;
	}
	.ref.tag {
		color: var(--warn);
		border-color: color-mix(in srgb, var(--warn) 50%, transparent);
		background: color-mix(in srgb, var(--warn) 10%, transparent);
	}
</style>
