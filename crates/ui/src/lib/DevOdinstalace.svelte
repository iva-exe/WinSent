<script>
	// Odinstalace jedné instalace nástroje: nejdřív přesně říct, co se
	// stane a co všechno na ni ukazuje, teprve pak se zeptat. Plán skládá
	// hostitel (devtools/odinstalace.rs) a při potvrzení si ho sestaví
	// znovu — spustí se jen příkaz, který je tady vidět. Běží pak
	// v konzoli té instalace, takže je vidět každý řádek.
	import { onMount } from 'svelte';
	import { invoke } from '@tauri-apps/api/core';
	import { LoaderCircle } from 'lucide-svelte';
	import { odinstalovat } from '$lib/devtools.svelte.js';
	import { systemPathInfo, smiDoKose, titulek } from '$lib/mandatory.js';

	let { tool, install, onclose } = $props();

	let plan = $state.raw(null);
	let chyba = $state('');
	let uklidPath = $state(true);
	let uklidPromennych = $state(true);

	onMount(async () => {
		try {
			const p = await invoke('devtool_uninstall_plan', {
				toolId: tool.id,
				installKey: install.key
			});
			// Druhá pojistka vedle hostitele: co má v aplikaci značku ochrany,
			// do koše nesmí ani odsud.
			const info = p.kos ? systemPathInfo(p.slozka ?? '') : null;
			if (info && !smiDoKose(info)) chyba = `${p.slozka}: ${titulek(info)}`;
			else plan = p;
		} catch (e) {
			chyba = String(e);
		}
	});

	const moje = (v) => v.filter((x) => x.uzivatel);
	const systemove = (v) => v.filter((x) => !x.uzivatel);
	let zadneOdkazy = $derived(
		plan &&
			!plan.path.length &&
			!plan.promenne.length &&
			!plan.zastupci.length &&
			!plan.zavisle.length &&
			!plan.npmrc.length &&
			plan.projekty &&
			!plan.projekty.length
	);

	function velikost(b) {
		if (b >= 1 << 30) return `${(b / (1 << 30)).toFixed(1)} GB`;
		if (b >= 1 << 20) return `${Math.round(b / (1 << 20))} MB`;
		return `${Math.max(1, Math.round(b / 1024))} kB`;
	}

	function potvrdit() {
		odinstalovat(tool, install, plan, {
			uklidPath: uklidPath && moje(plan.path).length > 0,
			uklidPromennych: uklidPromennych && moje(plan.promenne).length > 0
		});
		onclose();
	}
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && onclose()} />

{#snippet seznam(nadpis, polozky)}
	{#if polozky.length}
		<h3>{nadpis}</h3>
		<ul>
			{#each polozky.slice(0, 30) as x, n (n)}<li class="mono">{x}</li>{/each}
			{#if polozky.length > 30}<li>a dalších {polozky.length - 30}</li>{/if}
		</ul>
	{/if}
{/snippet}

<div class="dlg-backdrop" role="presentation" onclick={onclose}>
	<!-- svelte-ignore a11y_click_events_have_key_events -->
	<div
		class="dlg"
		role="dialog"
		aria-modal="true"
		aria-label="Odinstalace"
		tabindex="-1"
		onclick={(e) => e.stopPropagation()}
	>
		<h2>Odinstalovat {tool.name} {install.version ?? ''}?</h2>
		<p class="cesta mono">{install.path}</p>

		{#if chyba}
			<p class="d-why">{chyba}</p>
		{:else if !plan}
			<p class="d-note radek">
				<LoaderCircle size={14} class="spin" /> zjišťuji, co na instalaci ukazuje…
			</p>
		{:else}
			<p class="popis">{plan.popis}</p>
			<p class="prikaz mono">{plan.prikaz}</p>
			{#if plan.slozka}
				<p class="d-note">
					Zmizí složka <span class="mono">{plan.slozka}</span>{#if plan.velikost != null}
						({plan.velikost_neuplna ? 'víc než ' : ''}{velikost(plan.velikost)}){/if}.
				</p>
			{/if}
			{#each plan.varovani as v, n (n)}<p class="d-warn">{v}</p>{/each}
			{#if plan.procesy.length}
				<p class="d-warn">
					Právě z ní běží {plan.procesy.slice(0, 8).join(', ')} — dokud to nezavřeš, odinstalace se
					nespustí.
				</p>
			{/if}

			<div class="odkazy">
				{#if plan.projekty == null}
					<h3>Projekty</h3>
					<p class="d-note">Seznam projektů ještě není načtený — otevři záložku Projekty.</p>
				{:else}
					{@render seznam(
						'Projekty, které ho používají',
						plan.projekty.map((p) => p.path)
					)}
				{/if}
				{@render seznam('Závisí na ní', plan.zavisle)}
				{@render seznam(
					'PATH uživatele',
					moje(plan.path).map((x) => x.hodnota)
				)}
				{@render seznam(
					'Proměnné uživatele',
					moje(plan.promenne).map((x) => `${x.nazev} = ${x.hodnota}`)
				)}
				{@render seznam('PATH a proměnné systému (zůstanou beze změny)', [
					...systemove(plan.path).map((x) => x.hodnota),
					...systemove(plan.promenne).map((x) => `${x.nazev} = ${x.hodnota}`)
				])}
				{@render seznam('Nastavení npm', plan.npmrc)}
				{@render seznam('Zástupci v nabídce Start', plan.zastupci)}
				{@render seznam('Zůstanou nainstalované', plan.zustane)}
				{#if zadneOdkazy}<p class="d-note">Nic dalšího na ni neukazuje.</p>{/if}
			</div>

			{#if moje(plan.path).length}
				<label><input type="checkbox" bind:checked={uklidPath} /> Odebrat i z PATH uživatele</label>
			{/if}
			{#if moje(plan.promenne).length}
				<label>
					<input type="checkbox" bind:checked={uklidPromennych} /> Odebrat i proměnné uživatele
				</label>
			{/if}
		{/if}

		<div class="d-actions">
			<button class="d-btn" onclick={onclose}>{chyba ? 'Zavřít' : 'Zrušit'}</button>
			{#if plan}
				<button class="d-btn primary" onclick={potvrdit}>
					{plan.kos ? 'Přesunout do koše' : 'Odinstalovat'}
				</button>
			{/if}
		</div>
	</div>
</div>

<style>
	/* Vzhled dialogů z Programs. */
	.dlg-backdrop {
		position: fixed;
		inset: 0;
		background: rgba(8, 9, 11, 0.62);
		display: grid;
		place-items: center;
		z-index: 40;
	}
	.dlg {
		width: min(640px, 92vw);
		max-height: 88vh;
		display: flex;
		flex-direction: column;
		background: #16171c;
		border: 1px solid var(--border-strong);
		border-radius: var(--radius-lg);
		padding: 20px 22px;
		outline: none;
	}
	h2 {
		font-size: 1.05rem;
	}
	.cesta {
		margin: 2px 0 12px;
		font-size: var(--fs-sm);
		color: var(--text-faint);
		word-break: break-all;
	}
	.popis {
		margin: 0 0 8px;
		font-size: var(--fs-lg);
		line-height: 1.5;
	}
	.prikaz {
		margin: 0 0 10px;
		padding: 6px 10px;
		font-size: var(--fs-sm);
		border: 1px dashed var(--border-strong);
		border-radius: var(--radius-sm);
		word-break: break-all;
		user-select: text;
	}
	.odkazy {
		overflow-y: auto;
		min-height: 0;
		margin-bottom: 12px;
	}
	.odkazy h3 {
		margin: 8px 0 2px;
		font-size: var(--fs-sm);
		font-weight: 600;
		color: var(--text-dim);
	}
	.odkazy ul {
		list-style: none;
		margin: 0;
		padding: 0;
	}
	.odkazy li {
		padding: 3px 0;
		font-size: var(--fs-sm);
		border-bottom: 1px dashed var(--border);
		word-break: break-all;
	}
	.d-why {
		color: var(--danger);
		font-size: var(--fs-lg);
		margin: 0 0 12px;
		line-height: 1.5;
	}
	.d-warn {
		color: var(--warn);
		font-size: var(--fs-md);
		margin: 0 0 8px;
		line-height: 1.5;
	}
	.d-note {
		margin: 0 0 8px;
		font-size: var(--fs-md);
		color: var(--text-faint);
		line-height: 1.5;
	}
	.radek {
		display: flex;
		align-items: center;
		gap: 8px;
	}
	label {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 3px 0;
		font-size: var(--fs-md);
		cursor: pointer;
	}
	.d-actions {
		display: flex;
		justify-content: flex-end;
		gap: 8px;
		margin-top: 12px;
	}
	.d-btn {
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		color: var(--text);
		font: inherit;
		font-size: var(--fs-lg);
		padding: 7px 14px;
		cursor: pointer;
	}
	.d-btn.primary {
		border-color: color-mix(in srgb, var(--warn) 50%, transparent);
		color: var(--warn);
	}
	.mono {
		font-family: var(--font-mono);
	}
</style>
