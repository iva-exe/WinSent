<script>
	// Strom souborů projektu, složka po složce: obsah se čte až při
	// rozbalení (hostitel vrací jen jednu úroveň). Složky závislostí
	// a sestavení (node_modules, target…) hostitel vynechá a jen je
	// vyjmenuje. Barvy a písmena = stav v gitu, tečka u složky =
	// nejzávažnější stav uvnitř.
	import { ChevronRight, Folder, FolderOpen, File, Link2 } from 'lucide-svelte';
	import DevStrom from './DevStrom.svelte';
	import { nacistSlozku, fmtVelikost, STAV_BARVA as BARVA, STAV_POPIS as POPIS } from '$lib/devdata.svelte.js';

	let { projektId, uzel = null, hloubka = 0 } = $props();

	let data = $state.raw(null);
	let chyba = $state('');
	let rozbalene = $state.raw(new Set());

	$effect(() => {
		const id = projektId;
		const u = uzel;
		data = null;
		chyba = '';
		rozbalene = new Set();
		nacistSlozku(id, u)
			.then((d) => {
				if (id === projektId && u === uzel) data = d;
			})
			.catch((e) => {
				if (id === projektId && u === uzel) chyba = String(e);
			});
	});

	function prepnout(id) {
		const n = new Set(rozbalene);
		if (n.has(id)) n.delete(id);
		else n.add(id);
		rozbalene = n;
	}

	let odsazeni = $derived(8 + hloubka * 14);
</script>

{#if chyba}
	<div class="t-info err" style:padding-left="{odsazeni + 18}px">{chyba}</div>
{:else if !data}
	<div class="t-info" style:padding-left="{odsazeni + 18}px">načítám…</div>
{:else}
	<ul class="t">
		{#each data.nodes as n (n.id ?? `f:${n.name}`)}
			{@const otevrena = n.dir && rozbalene.has(n.id)}
			<li>
				{#if n.dir}
					<button
						class="t-row"
						style:padding-left="{odsazeni}px"
						aria-expanded={otevrena}
						onclick={() => prepnout(n.id)}
					>
						<span class="t-chev" class:open={otevrena}><ChevronRight size={13} /></span>
						{#if otevrena}<FolderOpen size={14} />{:else}<Folder size={14} />{/if}
						<span class="t-name" style:color={n.status ? BARVA[n.status] : null}>{n.name}</span>
						{#if n.rollup && !n.status}
							<span
								class="t-dot"
								style:background={BARVA[n.rollup]}
								title="Uvnitř je: {POPIS[n.rollup] ?? n.rollup}"
							></span>
						{/if}
						{#if n.status}
							<span class="t-st" style:color={BARVA[n.status]} title={POPIS[n.status]}>{n.status}</span>
						{/if}
					</button>
					{#if otevrena}
						<DevStrom {projektId} uzel={n.id} hloubka={hloubka + 1} />
					{/if}
				{:else}
					<div class="t-row" style:padding-left="{odsazeni}px">
						<span class="t-chev"></span>
						{#if n.link}<Link2 size={14} />{:else}<File size={14} />{/if}
						<span class="t-name" style:color={n.status ? BARVA[n.status] : null}>{n.name}</span>
						{#if n.link}<span class="t-meta" title="Odkaz (symlink/junction) — strom ho neotevírá">odkaz</span>{/if}
						{#if n.size != null}<span class="t-meta">{fmtVelikost(n.size)}</span>{/if}
						{#if n.status}
							<span class="t-st" style:color={BARVA[n.status]} title={POPIS[n.status]}>{n.status}</span>
						{/if}
					</div>
				{/if}
			</li>
		{/each}
	</ul>
	{#if !data.nodes.length && !data.hidden.length}
		<div class="t-info" style:padding-left="{odsazeni + 18}px">prázdná složka</div>
	{/if}
	{#if data.hidden.length || data.truncated}
		<div class="t-info" style:padding-left="{odsazeni + 18}px">
			{#if data.hidden.length}skryto: {data.hidden.join(', ')}{/if}
			{#if data.truncated}{data.hidden.length ? ' · ' : ''}položek je víc, ukazuje se prvních 1000{/if}
		</div>
	{/if}
{/if}

<style>
	.t {
		list-style: none;
		margin: 0;
		padding: 0;
	}
	.t-row {
		width: 100%;
		display: flex;
		align-items: center;
		gap: 6px;
		padding-top: 2px;
		padding-bottom: 2px;
		padding-right: 8px;
		background: none;
		border: none;
		color: var(--text-dim);
		font: inherit;
		font-size: var(--fs-sm);
		text-align: left;
		min-width: 0;
	}
	button.t-row {
		cursor: pointer;
	}
	.t-row:hover {
		background: var(--surface-hover);
	}
	.t-chev {
		width: 13px;
		flex: none;
		display: inline-grid;
		place-items: center;
		color: var(--text-faint);
		transition: transform 0.12s ease;
	}
	.t-chev.open {
		transform: rotate(90deg);
	}
	.t-name {
		color: var(--text);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		min-width: 0;
	}
	.t-meta {
		margin-left: auto;
		font-family: var(--font-mono);
		font-size: var(--fs-2xs);
		color: var(--text-faint);
		white-space: nowrap;
	}
	.t-st {
		font-family: var(--font-mono);
		font-size: var(--fs-2xs);
		font-weight: 600;
		width: 12px;
		text-align: center;
		flex: none;
	}
	.t-meta + .t-st {
		margin-left: 0;
	}
	.t-name + .t-st,
	.t-dot + .t-st {
		margin-left: auto;
	}
	.t-dot {
		margin-left: auto;
		width: 6px;
		height: 6px;
		border-radius: 50%;
		flex: none;
	}
	.t-info {
		font-size: var(--fs-xs);
		color: var(--text-faint);
		padding-top: 3px;
		padding-bottom: 3px;
	}
	.t-info.err {
		color: var(--danger);
	}
</style>
