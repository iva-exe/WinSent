<script>
	// Strom souborů projektu, složka po složce: obsah se čte až při
	// rozbalení (hostitel vrací jen jednu úroveň). Složky závislostí
	// a sestavení (node_modules, target…) hostitel vynechá a jen je
	// vyjmenuje. Barvy a písmena = stav v gitu, tečka u složky =
	// nejzávažnější stav uvnitř. Klik na soubor ho otevře v IDE projektu
	// (hostitel soubor nikdy nespouští; bez IDE ho ukáže v Průzkumníku).
	import { invoke } from '@tauri-apps/api/core';
	import { ChevronRight, Folder, FolderOpen, File, Link2 } from 'lucide-svelte';
	import { rozbal } from '$lib/rozbal.js';
	import DevStrom from './DevStrom.svelte';
	import SymIkona from '$lib/SymIkona.svelte';
	import { symbolSouboru } from '$lib/symboly.js';
	import {
		nacistSlozku,
		fmtVelikost,
		projekty,
		STAV_BARVA as BARVA,
		STAV_POPIS as POPIS
	} from '$lib/devdata.svelte.js';
	import { openMenu, akceKopirovat, oddelovac } from '$lib/itemmenu.svelte.js';

	/// `cesta` = relativní cesta složky (jen pro kopírování, ke spuštění
	/// se nikdy nepoužije — hostitel bere cestu jen z id uzlu).
	let { projektId, uzel = null, hloubka = 0, cesta = '' } = $props();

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

	let chybaSouboru = $state('');
	async function otevritSoubor(n) {
		chybaSouboru = '';
		try {
			await invoke('dev_project_open_file', { id: projektId, node: n.id });
		} catch (e) {
			chybaSouboru = String(e);
		}
	}
	async function akceUzlu(n, action) {
		chybaSouboru = '';
		try {
			await invoke('dev_project_node_action', { id: projektId, node: n.id, action });
		} catch (e) {
			chybaSouboru = String(e);
		}
	}

	let koren = $derived((projekty.dto?.projects ?? []).find((p) => p.id === projektId)?.path ?? '');
	const plna = (rel) => (koren ? `${koren.replace(/[\\/]+$/, '')}\\${rel}` : rel);

	function menuUzlu(e, n) {
		const rel = cesta + n.name;
		const items = n.dir
			? [
					{ label: 'Otevřít v Průzkumníku', icon: 'folder', disabled: !n.id, run: () => akceUzlu(n, 'folder') },
					{ label: 'Terminál zde', icon: 'app', disabled: !n.id, run: () => akceUzlu(n, 'terminal') },
					oddelovac,
					akceKopirovat(plna(rel), 'Kopírovat cestu'),
					akceKopirovat(rel, 'Kopírovat relativní cestu')
				]
			: [
					{ label: 'Otevřít v IDE', icon: 'open', disabled: !n.id, run: () => otevritSoubor(n) },
					{ label: 'Zobrazit ve složce', icon: 'folder', disabled: !n.id, run: () => akceUzlu(n, 'reveal') },
					oddelovac,
					akceKopirovat(plna(rel), 'Kopírovat cestu'),
					akceKopirovat(rel, 'Kopírovat relativní cestu')
				];
		openMenu(e, { title: n.name, subtitle: rel, hledat: [n.name], items });
	}
</script>

{#if chyba}
	<div class="t-info err" style:padding-left="{odsazeni + 18}px">{chyba}</div>
{:else if !data}
	<div class="t-info" style:padding-left="{odsazeni + 18}px">načítám…</div>
{:else}
	{#if chybaSouboru}
		<div class="t-info err" style:padding-left="{odsazeni + 18}px">{chybaSouboru}</div>
	{/if}
	<ul class="t" in:rozbal={{ ms: hloubka ? 200 : 0, od: 22 }}>
		{#each data.nodes as n (n.id ?? `f:${n.name}`)}
			{@const otevrena = n.dir && rozbalene.has(n.id)}
			<li>
				{#if n.dir}
					<button
						class="t-row"
						style:padding-left="{odsazeni}px"
						aria-expanded={otevrena}
						onclick={() => prepnout(n.id)}
						oncontextmenu={(e) => menuUzlu(e, n)}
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
						<!-- Otevírá se až seznam uvnitř, jakmile dorazí. -->
						<div out:rozbal>
							<DevStrom {projektId} uzel={n.id} hloubka={hloubka + 1} cesta={`${cesta}${n.name}\\`} />
						</div>
					{/if}
				{:else}
					{#snippet obsah()}
						<span class="t-chev"></span>
						{#if n.link}<Link2 size={14} />{:else if symbolSouboru(n.name)}<SymIkona src={symbolSouboru(n.name)} size={14} />{:else}<File size={14} />{/if}
						<span class="t-name" style:color={n.status ? BARVA[n.status] : null}>{n.name}</span>
						{#if n.link}<span class="t-meta" title="Odkaz (symlink/junction) — strom ho neotevírá">odkaz</span>{/if}
						{#if n.size != null}<span class="t-meta">{fmtVelikost(n.size)}</span>{/if}
						{#if n.status}
							<span class="t-st" style:color={BARVA[n.status]} title={POPIS[n.status]}>{n.status}</span>
						{/if}
					{/snippet}
					{#if n.id}
						<button
							class="t-row"
							style:padding-left="{odsazeni}px"
							title="Otevřít v IDE projektu"
							onclick={() => otevritSoubor(n)}
							oncontextmenu={(e) => menuUzlu(e, n)}
						>
							{@render obsah()}
						</button>
					{:else}
						<div class="t-row" style:padding-left="{odsazeni}px">{@render obsah()}</div>
					{/if}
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
