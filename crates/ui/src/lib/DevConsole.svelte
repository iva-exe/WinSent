<script>
	// Konzole v dolní polovině detailu Vývojářských nástrojů — jako
	// spodní lišta v IDE. Ukazuje aktualizační příkaz, který sestavil
	// hostitel, a spustí ho až na kliknutí. Stav (proces, výstup) drží
	// $lib/devtools.svelte.js, takže odchod do jiné sekce běh nepřeruší
	// a po návratu je výstup pořád tady.
	import { tick } from 'svelte';
	import { Play, Square, X, CornerDownLeft, SquareTerminal } from 'lucide-svelte';
	import { konzole, spustit, poslat, zastavit, zavritKonzoli } from '$lib/devtools.svelte.js';

	let vystupEl = $state(null);
	let vstupEl = $state(null);
	let vstup = $state('');
	// Drží se konzole u posledního řádku? Kdo odroluje nahoru číst
	// starší výstup, tomu ho nové řádky nesmí pořád strhávat dolů.
	let dole = true;

	function priRolovani() {
		if (!vystupEl) return;
		dole = vystupEl.scrollHeight - vystupEl.scrollTop - vystupEl.clientHeight < 24;
	}

	$effect(() => {
		konzole.radky;
		if (!dole || !vystupEl) return;
		tick().then(() => {
			if (vystupEl) vystupEl.scrollTop = vystupEl.scrollHeight;
		});
	});

	// Jakmile příkaz běží, kurzor do vstupu — první, co obvykle chce,
	// je odpověď na „Continue? [Y/n]".
	$effect(() => {
		if (konzole.stav === 'bezi') tick().then(() => vstupEl?.focus());
	});

	async function odeslat(e) {
		e.preventDefault();
		if (konzole.stav !== 'bezi') return;
		const t = vstup;
		vstup = '';
		dole = true;
		await poslat(t);
	}

	function start() {
		dole = true;
		spustit();
	}

	// Stavový řádek pod výstupem.
	let stavText = $derived.by(() => {
		if (konzole.nacita) return { t: 'zjišťuji příkaz…', c: '' };
		if (konzole.stav === 'startuje') return { t: 'spouštím…', c: '' };
		if (konzole.stav === 'bezi')
			return { t: konzole.zastavuje ? 'zastavuji…' : 'běží', c: 'run' };
		if (konzole.stav === 'konec') {
			if (konzole.prerusen) return { t: 'zastaveno', c: 'warn' };
			if (konzole.chyba && konzole.kod == null) return { t: 'nespustilo se', c: 'err' };
			if (konzole.kod === 0) return { t: 'hotovo (0)', c: 'ok' };
			if (konzole.kod == null) return { t: 'skončilo bez návratového kódu', c: 'warn' };
			return { t: `skončilo s chybou (${konzole.kod})`, c: 'err' };
		}
		return { t: konzole.prikaz ? 'připraveno — spustí se až na kliknutí' : '', c: '' };
	});
</script>

<section class="con" aria-label="Konzole">
	<header class="con-head">
		<SquareTerminal size={15} />
		<span class="con-title">
			{konzole.cil?.nazev}
			{#if konzole.cil?.verze}<span class="con-ver mono">{konzole.cil.verze}</span>{/if}
		</span>
		<!-- Příkaz je jen k přečtení: skládá ho hostitel z pevného
		     seznamu a UI ho nikdy neposílá zpátky. Pole k úpravě by
		     slibovalo, že se spustí, co tam kdo napíše. -->
		{#if konzole.prikaz}
			<code class="con-cmd mono" title={konzole.prikaz.cwd ? `ve složce ${konzole.prikaz.cwd}` : ''}
				>{konzole.prikaz.display}</code
			>
		{:else}
			<span class="con-cmd none"></span>
		{/if}
		{#if konzole.stav === 'bezi' || konzole.stav === 'startuje'}
			<button
				class="con-btn stop"
				onclick={zastavit}
				disabled={konzole.stav !== 'bezi' || konzole.zastavuje}
				title="Ukončí příkaz i procesy, které spustil"
			>
				<Square size={13} /> Zastavit
			</button>
		{:else if konzole.prikaz}
			<button
				class="con-btn primary"
				onclick={start}
				disabled={konzole.nacita}
				title="Spustí příkaz pod tvým účtem"
			>
				<Play size={13} />
				{konzole.stav === 'konec' ? 'Spustit znovu' : 'Spustit'}
			</button>
		{/if}
		<button
			class="con-btn icon"
			onclick={zavritKonzoli}
			disabled={konzole.bezi}
			title={konzole.bezi ? 'Nejdřív příkaz zastav' : 'Zavřít konzoli'}
			aria-label="Zavřít konzoli"
		>
			<X size={15} />
		</button>
	</header>

	{#if konzole.prikaz?.note}
		<p class="con-note">{konzole.prikaz.note}</p>
	{/if}

	<div class="con-out mono" bind:this={vystupEl} onscroll={priRolovani}>
		{#if konzole.nacita}
			<p class="con-empty">zjišťuji aktualizační příkaz…</p>
		{:else if !konzole.prikaz && !konzole.chyba}
			<p class="con-empty">
				Tenhle nástroj aktualizuje jeho vlastní instalátor — Winsent pro něj příkaz nemá.
				Stáhni novou verzi od výrobce, nebo použij správce balíčků, kterým jsi ho instaloval.
			</p>
		{:else if !konzole.radky.length && konzole.stav === 'ceka'}
			<p class="con-empty">Příkaz se spustí, až klikneš na Spustit. Výstup se ukáže tady.</p>
		{/if}
		{#each konzole.radky as r (r.id)}
			<div class="ln {r.druh}">{r.text || ' '}</div>
		{/each}
		{#if konzole.chyba}
			<div class="ln err">{konzole.chyba}</div>
		{/if}
	</div>

	<form class="con-in" onsubmit={odeslat}>
		<span class="con-prompt mono">&gt;</span>
		<input
			class="mono"
			bind:this={vstupEl}
			bind:value={vstup}
			disabled={konzole.stav !== 'bezi'}
			placeholder={konzole.stav === 'bezi' ? 'odpověď příkazu (Enter odešle)' : ''}
			spellcheck="false"
			autocomplete="off"
		/>
		<button
			class="con-btn icon"
			type="submit"
			disabled={konzole.stav !== 'bezi'}
			title="Odeslat"
			aria-label="Odeslat"
		>
			<CornerDownLeft size={14} />
		</button>
		<span class="con-stav {stavText.c}">{stavText.t}</span>
	</form>
</section>

<style>
	/* Průhledná jako ostatní panely — jen o odstín tmavší, ať je vidět,
	   kde končí detail a začíná výstup. */
	.con {
		flex: 1 1 0;
		min-height: 0;
		display: flex;
		flex-direction: column;
		border-top: 1px dashed var(--border-strong);
		background: color-mix(in srgb, var(--bg) 30%, transparent);
	}
	.con-head {
		display: flex;
		align-items: center;
		gap: 10px;
		padding: 7px 10px 7px 14px;
		border-bottom: 1px dashed var(--border);
		color: var(--text-dim);
	}
	.con-head > :global(svg) {
		flex: none;
	}
	.con-title {
		font-size: var(--fs-md);
		color: var(--text);
		white-space: nowrap;
	}
	.con-ver {
		margin-left: 6px;
		font-size: var(--fs-2xs);
		color: var(--text-faint);
	}
	.con-cmd {
		flex: 1;
		min-width: 0;
		font-size: var(--fs-sm);
		color: var(--text);
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		padding: 3px 8px;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		/* Příkaz si člověk chce zkopírovat do vlastního terminálu. */
		user-select: text;
	}
	.con-cmd.none {
		background: none;
		border-color: transparent;
	}
	.con-btn {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		color: var(--text-dim);
		font: inherit;
		font-size: var(--fs-sm);
		padding: 4px 11px;
		cursor: pointer;
		white-space: nowrap;
		flex: none;
	}
	.con-btn:hover:not(:disabled) {
		color: var(--text);
		border-color: var(--border-strong);
	}
	.con-btn:disabled {
		opacity: 0.45;
		cursor: default;
	}
	.con-btn.icon {
		padding: 4px 6px;
	}
	/* Spustit mění nainstalované nástroje — jantarově jako potvrzovací
	   tlačítka v Programs, ne zeleně jako „všechno v pořádku". */
	.con-btn.primary {
		color: var(--warn);
		border-color: color-mix(in srgb, var(--warn) 50%, transparent);
	}
	.con-btn.primary:hover:not(:disabled) {
		color: var(--warn);
		background: color-mix(in srgb, var(--warn) 12%, transparent);
		border-color: var(--warn);
	}
	.con-btn.stop {
		color: var(--danger);
		border-color: color-mix(in srgb, var(--danger) 45%, transparent);
	}
	.con-btn.stop:hover:not(:disabled) {
		color: var(--danger);
		border-color: var(--danger);
	}
	.con-note {
		margin: 0;
		padding: 6px 14px;
		font-size: var(--fs-sm);
		color: var(--text-dim);
		border-bottom: 1px dashed var(--border);
		line-height: 1.45;
	}
	.con-out {
		flex: 1;
		min-height: 0;
		overflow: auto;
		padding: 8px 14px;
		font-size: var(--fs-xs);
		line-height: 1.5;
		/* Výstup se kopíruje do hlášení chyb a vyhledávání. */
		user-select: text;
	}
	.con-empty {
		margin: 0;
		color: var(--text-faint);
		font-family: var(--font-ui);
		font-size: var(--fs-sm);
		line-height: 1.5;
		max-width: 70ch;
	}
	.ln {
		white-space: pre-wrap;
		word-break: break-word;
		color: var(--text-dim);
	}
	.ln.err {
		color: var(--warn);
	}
	.ln.in {
		color: var(--text);
	}
	.ln.in::before {
		content: '> ';
		color: var(--text-faint);
	}
	.ln.sys {
		color: var(--text-faint);
	}
	.con-in {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 6px 10px 6px 14px;
		border-top: 1px dashed var(--border);
	}
	.con-prompt {
		color: var(--text-faint);
		font-size: var(--fs-sm);
	}
	.con-in input {
		flex: 1;
		min-width: 0;
		background: none;
		border: none;
		outline: none;
		color: var(--text);
		font-size: var(--fs-sm);
		padding: 3px 0;
	}
	.con-in input:disabled {
		cursor: default;
	}
	.con-stav {
		font-family: var(--font-mono);
		font-size: var(--fs-2xs);
		color: var(--text-faint);
		white-space: nowrap;
		flex: none;
	}
	.con-stav.run {
		color: var(--ok);
		text-shadow: var(--glow-ok);
	}
	.con-stav.ok {
		color: var(--ok);
	}
	.con-stav.warn {
		color: var(--warn);
	}
	.con-stav.err {
		color: var(--danger);
	}
	.mono {
		font-family: var(--font-mono);
	}
</style>
