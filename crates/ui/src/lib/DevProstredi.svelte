<script>
	// Dev tools → Prostředí: PATH a proměnné, na kterých stojí vývojové
	// nástroje, tak jak je uvidí nově otevřený terminál (hostitel je čte
	// z registru, devtools/prostredi.rs). Jen čtení — nic se tu nemění.
	// Upozorní na složky, které neexistují, na duplicity a na programy,
	// které zastíní dřívější složka PATH.
	import { onMount } from 'svelte';
	import { invoke } from '@tauri-apps/api/core';
	import { Variable, FolderOpen, TriangleAlert } from 'lucide-svelte';
	import { openMenu, akceKopirovat, akceOtevritUmisteni, oddelovac } from '$lib/itemmenu.svelte.js';
	import { prostredi, nacistProstredi, kdyzViditelne, pocet } from '$lib/devdata.svelte.js';

	onMount(() => kdyzViditelne(() => nacistProstredi(false)));

	const problemPath = (p) => !p.exists || p.duplicate_of != null || p.shadowed_total > 0;
	const problemVar = (v) => v.missing.length > 0;

	let f = $derived(prostredi.filter.trim().toLowerCase());

	let polozkyPath = $derived(
		(prostredi.dto?.path ?? []).filter(
			(p) =>
				(prostredi.rezim !== 'problemy' || problemPath(p)) &&
				(!f ||
					p.dir.toLowerCase().includes(f) ||
					p.raw.toLowerCase().includes(f) ||
					p.shadowed.some((s) => s.name.includes(f)))
		)
	);
	let promenne = $derived(
		(prostredi.dto?.vars ?? []).filter(
			(v) =>
				(prostredi.rezim !== 'problemy' || problemVar(v)) &&
				(!f || v.name.toLowerCase().includes(f) || v.value.toLowerCase().includes(f))
		)
	);
	let problemu = $derived(
		(prostredi.dto?.path ?? []).filter(problemPath).length +
			(prostredi.dto?.vars ?? []).filter(problemVar).length
	);

	const klicVar = (v) => `var:${v.name}:${v.scope}`;
	let vybranaPath = $derived(
		(prostredi.dto?.path ?? []).find((p) => `path:${p.pos}` === prostredi.vybrana) ?? null
	);
	let vybranaVar = $derived(
		(prostredi.dto?.vars ?? []).find((v) => klicVar(v) === prostredi.vybrana) ?? null
	);
	const podlePozice = (pos) => (prostredi.dto?.path ?? []).find((p) => p.pos === pos);
	const scope = (s) => (s === 'user' ? 'uživatel' : 'systém');

	async function otevrit(path) {
		try {
			await invoke('open_path', { path });
		} catch {
			/* složka neexistuje */
		}
	}

	function menuPath(e, p) {
		openMenu(e, {
			title: p.dir,
			subtitle: `PATH č. ${p.pos} · ${scope(p.scope)}`,
			hledat: [p.dir],
			items: [akceOtevritUmisteni(p.dir), oddelovac, akceKopirovat(p.dir, 'Kopírovat cestu')]
		});
	}
</script>

{#if prostredi.chyba}
	<p class="empty">Prostředí nejde přečíst: {prostredi.chyba}</p>
{:else}
	<div class="cols">
		<ul class="list">
			<li class="list-filtr">
				<div class="mini-seg" role="radiogroup" aria-label="Filtr prostředí">
					<button
						role="radio"
						aria-checked={prostredi.rezim === 'vse'}
						class:on={prostredi.rezim === 'vse'}
						onclick={() => (prostredi.rezim = 'vse')}>vše</button
					>
					<button
						role="radio"
						aria-checked={prostredi.rezim === 'problemy'}
						class:on={prostredi.rezim === 'problemy'}
						onclick={() => (prostredi.rezim = 'problemy')}
					>
						jen problémy{#if problemu}<i>{problemu}</i>{/if}
					</button>
				</div>
			</li>
			{#if !prostredi.dto}
				<li class="empty-row label-tech">čtu PATH a proměnné…</li>
			{:else}
				<li class="grp-head label-tech">PATH · pořadí, v jakém ho prochází terminál</li>
				{#each polozkyPath as p (p.pos)}
					<li>
						<button
							class="row"
							class:active={prostredi.vybrana === `path:${p.pos}`}
							onclick={() => (prostredi.vybrana = `path:${p.pos}`)}
							oncontextmenu={(e) => menuPath(e, p)}
						>
							<span class="pos mono">{p.pos}</span>
							<span class="row-main">
								<span class="row-title mono pth" class:gone={!p.exists}>{p.dir}</span>
								<span class="row-pub">
									{scope(p.scope)}
									{#if !p.exists}· <span class="bad">neexistuje</span>{/if}
									{#if p.duplicate_of != null}· <span class="bad">duplicita č. {p.duplicate_of}</span>{/if}
									{#if p.shadowed_total}· <span class="warn">{p.shadowed_total} zastíněných</span>{/if}
								</span>
							</span>
						</button>
					</li>
				{:else}
					<li class="empty-row label-tech">nic</li>
				{/each}
				<li class="grp-head label-tech">Proměnné pro vývoj</li>
				{#each promenne as v (klicVar(v))}
					<li>
						<button
							class="row"
							class:active={prostredi.vybrana === klicVar(v)}
							onclick={() => (prostredi.vybrana = klicVar(v))}
						>
							<Variable size={16} />
							<span class="row-main">
								<span class="row-title mono">{v.name}</span>
								<span class="row-pub mono">
									{scope(v.scope)}{#if v.overridden} · přebitá uživatelskou{/if} · {v.value}
								</span>
							</span>
							{#if v.missing.length}
								<span class="w-ico" title="Odkazuje na neexistující cestu"><TriangleAlert size={13} /></span>
							{/if}
						</button>
					</li>
				{:else}
					<li class="empty-row label-tech">žádná nastavená</li>
				{/each}
			{/if}
		</ul>

		<section class="detail">
			<div class="d-horni">
				{#if vybranaPath}
					{@const p = vybranaPath}
					<div class="d-head">
						<FolderOpen size={28} />
						<div class="d-title">
							<h2 class="mono pth-h">{p.dir}</h2>
							<span class="d-meta">položka PATH č. {p.pos} · {scope(p.scope)}</span>
						</div>
					</div>
					<dl class="facts">
						<dt>V registru</dt>
						<dd class="mono">{p.raw}</dd>
						<dt>Stav</dt>
						<dd>
							{#if !p.exists}
								<span class="bad">složka neexistuje — terminál ji jen přeskočí (stačí ji z PATH odebrat)</span>
							{:else if p.duplicate_of != null}
								<span class="bad">
									stejná složka už je v PATH dřív (č. {p.duplicate_of}) — tahle položka nic nepřidává
								</span>
							{:else}
								<span class="ok">v pořádku</span>
							{/if}
						</dd>
					</dl>
					{#if p.exists}
						<button class="link-btn" onclick={() => otevrit(p.dir)}>Otevřít v Průzkumníku</button>
					{/if}
					{#if p.shadowed.length}
						<h3 class="sec-h label-tech">
							Zastíněné programy <span class="sec-n">{p.shadowed_total}</span>
						</h3>
						<p class="hint">
							Terminál spustí program se stejným jménem z dřívější složky PATH; tyhle odsud nespustí,
							dokud se nenapíše celá cesta.
						</p>
						<table class="k-tab">
							<thead>
								<tr><th>Program</th><th>Vyhraje složka</th></tr>
							</thead>
							<tbody>
								{#each p.shadowed as s (s.name)}
									<tr>
										<td class="mono">{s.name}</td>
										<td class="mono faint">č. {s.by_pos} · {podlePozice(s.by_pos)?.dir ?? ''}</td>
									</tr>
								{/each}
							</tbody>
						</table>
						{#if p.shadowed_total > p.shadowed.length}
							<p class="hint">a dalších {p.shadowed_total - p.shadowed.length}</p>
						{/if}
					{/if}
				{:else if vybranaVar}
					{@const v = vybranaVar}
					<div class="d-head">
						<Variable size={28} />
						<div class="d-title">
							<h2 class="mono">{v.name}</h2>
							<span class="d-meta">{scope(v.scope)}{#if v.overridden} · uživatelská proměnná stejného jména ji přebíjí{/if}</span>
						</div>
					</div>
					<ul class="hodnoty mono">
						{#each v.value.split(';').filter((x) => x.trim()) as c, n (n)}
							<li class:bad={v.missing.includes(c.trim())}>
								{c}{#if v.missing.includes(c.trim())}<span class="tag">neexistuje</span>{/if}
							</li>
						{/each}
					</ul>
				{:else}
					<div class="d-none-sel">
						<Variable size={30} />
						{#if prostredi.dto}
							<p>
								PATH má {pocet(prostredi.dto.path.length, 'položku', 'položky', 'položek')}.
								{problemu
									? `${pocet(problemu, 'věc stojí', 'věci stojí', 'věcí stojí')} za pozornost — filtr „jen problémy".`
									: 'Žádná neexistující složka, duplicita ani zastínění.'}
							</p>
						{/if}
						<p>Vyber položku vlevo. Nic se tu nemění — PATH upravíš v Nastavení systému.</p>
					</div>
				{/if}
			</div>
		</section>
	</div>
{/if}

<style>
	.pos {
		font-size: var(--fs-2xs);
		color: var(--text-faint);
		min-width: 22px;
		text-align: right;
		flex: none;
	}
	.pth {
		font-size: var(--fs-md);
		direction: rtl;
		text-align: left;
	}
	.pth.gone {
		color: var(--text-faint);
		text-decoration: line-through;
	}
	.pth-h {
		font-size: var(--fs-lg) !important;
		word-break: break-all;
	}
	.bad {
		color: var(--danger);
	}
	.warn {
		color: var(--warn);
	}
	.ok {
		color: var(--ok);
	}
	.faint {
		color: var(--text-faint);
	}
	.w-ico {
		color: var(--warn);
		display: inline-grid;
		flex: none;
	}
	.facts {
		display: grid;
		grid-template-columns: max-content 1fr;
		gap: 6px 16px;
		margin: 0 0 10px;
		font-size: var(--fs-md);
	}
	.facts dt {
		color: var(--text-faint);
		font-size: var(--fs-sm);
	}
	.facts dd {
		margin: 0;
		min-width: 0;
		word-break: break-all;
		font-size: var(--fs-sm);
	}
	.link-btn {
		background: none;
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		color: var(--text-dim);
		font: inherit;
		font-size: var(--fs-sm);
		padding: 3px 10px;
		cursor: pointer;
	}
	.link-btn:hover {
		color: var(--text);
		border-color: var(--border-strong);
	}
	.sec-h {
		margin: 16px 0 6px;
		font-size: var(--fs-2xs);
		color: var(--text-faint);
		font-weight: 500;
		display: flex;
		align-items: baseline;
		gap: 8px;
	}
	.sec-n {
		font-family: var(--font-mono);
	}
	.hint {
		margin: 0 0 8px;
		font-size: var(--fs-xs);
		color: var(--text-faint);
	}
	.k-tab {
		width: 100%;
		border-collapse: collapse;
		font-size: var(--fs-sm);
		table-layout: fixed;
	}
	.k-tab th {
		text-align: left;
		font-weight: 500;
		font-size: var(--fs-2xs);
		color: var(--text-faint);
		text-transform: uppercase;
		letter-spacing: 0.06em;
		padding: 4px 8px;
		border-bottom: 1px solid var(--border);
	}
	.k-tab th:first-child {
		width: 30%;
	}
	.k-tab td {
		padding: 3px 8px;
		border-bottom: 1px dashed var(--border);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.hodnoty {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 3px;
		font-size: var(--fs-sm);
		color: var(--text-dim);
		word-break: break-all;
	}
	.tag {
		margin-left: 8px;
		font-family: var(--font-ui);
		font-size: var(--fs-2xs);
		border: 1px solid color-mix(in srgb, var(--danger) 45%, transparent);
		border-radius: 999px;
		padding: 0 6px;
	}
</style>
