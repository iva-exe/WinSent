<script>
	// Konzole v dolní části detailu — jako terminál v IDE. Každý nástroj
	// (instalace) i projekt má svou (stav v $lib/devtools.svelte.js), takže
	// přepnutí jinam ji neukáže a návrat ukáže přesně tu, která byla.
	//
	// Píše se rovnou do ní: aktualizační příkaz od hostitele čeká
	// předvyplněný na vstupním řádku a spustí se až Enterem. Za běhu jde
	// napsaný řádek na vstup procesu (odpovědi na „[Y/n]"), po skončení
	// se dá psát další příkaz — ten poběží přes cmd.exe pod účtem
	// uživatele, jako v jeho vlastním terminálu. Ctrl+C zastaví celý strom
	// procesů, šipky nahoru/dolů listují historií.
	import { tick } from 'svelte';
	import { Square, X, SquareTerminal, GripHorizontal, Eraser, Download } from 'lucide-svelte';
	import {
		konzole,
		odeslat,
		zastavit,
		zavritKonzoli,
		vycistitVystup,
		ulozitVysku,
		stahnoutZaznam,
		zapisKodu,
		VYSKA_MIN,
		VYSKA_MAX
	} from '$lib/devtools.svelte.js';

	let { k } = $props();

	let vystupEl = $state(null);
	let vstupEl = $state(null);
	// Křížek za běhu: nejdřív se zeptat (v řádku, ne dialogem).
	let potvrdit = $state(false);
	// Pozice v historii při listování šipkami (-1 = rozepsaný řádek).
	let hIdx = -1;
	let rozepsany = '';
	// Drží se konzole u posledního řádku? Kdo odroluje nahoru číst
	// starší výstup, tomu ho nové řádky nesmí pořád strhávat dolů.
	let dole = true;

	function priRolovani() {
		if (!vystupEl) return;
		dole = vystupEl.scrollHeight - vystupEl.scrollTop - vystupEl.clientHeight < 24;
	}

	$effect(() => {
		k.radky;
		// Točítko je poslední řádek výstupu — ať je vidět i po startu.
		k.stav;
		if (!dole || !vystupEl) return;
		tick().then(() => {
			if (vystupEl) vystupEl.scrollTop = vystupEl.scrollHeight;
		});
	});

	// Kurzor do vstupu: po otevření, předvyplnění, startu a konci běhu.
	$effect(() => {
		k.fokus;
		tick().then(() => vstupEl?.focus());
	});

	// Jiná konzole = jiná historie i potvrzení.
	$effect(() => {
		k.klic;
		potvrdit = false;
		hIdx = -1;
		dole = true;
	});

	function enter() {
		hIdx = -1;
		dole = true;
		odeslat(k);
	}

	function klavesy(e) {
		if (e.key === 'Enter') {
			e.preventDefault();
			enter();
			return;
		}
		// Ctrl+C bez výběru: za běhu zastavit, jinak smazat řádek — jako
		// v terminálu. S výběrem zůstává kopírování.
		if ((e.key === 'c' || e.key === 'C') && e.ctrlKey && !e.shiftKey && !e.altKey) {
			const el = e.currentTarget;
			if (el.selectionStart !== el.selectionEnd) return;
			e.preventDefault();
			if (k.stav === 'bezi') zastavit(k);
			else {
				k.vstup = '';
				hIdx = -1;
			}
			return;
		}
		if ((e.key === 'l' || e.key === 'L') && e.ctrlKey) {
			e.preventDefault();
			vycistitVystup(k);
			return;
		}
		if (k.bezi) return;
		const h = k.historie;
		if (e.key === 'ArrowUp' && h.length) {
			e.preventDefault();
			if (hIdx === -1) {
				rozepsany = k.vstup;
				hIdx = h.length - 1;
			} else if (hIdx > 0) hIdx--;
			k.vstup = h[hIdx];
		} else if (e.key === 'ArrowDown' && hIdx !== -1) {
			e.preventDefault();
			if (hIdx < h.length - 1) {
				hIdx++;
				k.vstup = h[hIdx];
			} else {
				hIdx = -1;
				k.vstup = rozepsany;
			}
		}
	}

	function zavrit() {
		if (k.bezi) {
			potvrdit = true;
			return;
		}
		zavritKonzoli(k);
	}

	// Přetažení horního okraje nahoru = vyšší konzole.
	function tahni(e) {
		if (e.button !== 0) return;
		e.preventDefault();
		const el = e.currentTarget;
		el.setPointerCapture(e.pointerId);
		const y0 = e.clientY;
		const h0 = konzole.vyska;
		const pohyb = (ev) => {
			konzole.vyska = Math.min(VYSKA_MAX, Math.max(VYSKA_MIN, h0 + (y0 - ev.clientY)));
		};
		const konec = () => {
			el.removeEventListener('pointermove', pohyb);
			el.removeEventListener('pointerup', konec);
			el.removeEventListener('pointercancel', konec);
			ulozitVysku(konzole.vyska);
		};
		el.addEventListener('pointermove', pohyb);
		el.addEventListener('pointerup', konec);
		el.addEventListener('pointercancel', konec);
	}

	/// Klik do výstupu (bez výběru textu) = psát do vstupu.
	function klikVystup() {
		if (!window.getSelection()?.toString()) vstupEl?.focus();
	}

	// Točítko za běhu (jako v terminálu). Snímek se mění jen při viditelném
	// okně a jen dokud příkaz běží — jinak nic netiká.
	const SNIMKY = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
	let snimek = $state(0);
	$effect(() => {
		if (k.stav !== 'bezi' || k.zastavuje) return;
		const t = setInterval(() => {
			if (!document.hidden) snimek = (snimek + 1) % SNIMKY.length;
		}, 90);
		return () => clearInterval(t);
	});

	let predvyplneny = $derived(!!k.prikaz && k.vstup === k.prikaz.display && !k.bezi);

	// Stavový řádek.
	let stavText = $derived.by(() => {
		if (k.nacita) return { t: 'zjišťuji příkaz…', c: '' };
		if (k.stav === 'startuje') return { t: 'spouštím…', c: '' };
		if (k.stav === 'bezi') return { t: k.zastavuje ? 'zastavuji…' : '', c: 'run' };
		if (k.stav === 'konec') {
			if (k.prerusen) return { t: 'zastaveno', c: 'warn' };
			if (k.chyba && k.kod == null) return { t: 'nespustilo se', c: 'err' };
			const kod = k.kod == null ? '' : ` (${zapisKodu(k.kod)})`;
			return k.ok ? { t: `hotovo${kod}`, c: 'ok' } : { t: `chyba${kod}`, c: 'err' };
		}
		return { t: '', c: '' };
	});

	let kde = $derived(
		k.cil?.druh === 'projekt'
			? `ve složce ${k.cil.cesta}`
			: predvyplneny && k.prikaz?.cwd
				? `ve složce ${k.prikaz.cwd}`
				: 'v profilu uživatele'
	);
</script>

<section class="con" aria-label="Konzole" style:height="{konzole.vyska}px">
	<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
	<div
		class="con-grip"
		role="separator"
		aria-orientation="horizontal"
		aria-label="Výška konzole"
		title="Táhni nahoru nebo dolů — výška konzole"
		onpointerdown={tahni}
	>
		<GripHorizontal size={12} />
	</div>
	<header class="con-head">
		<SquareTerminal size={15} />
		<span class="con-title">
			{k.cil?.nazev}
			{#if k.cil?.verze}<span class="con-ver mono">{k.cil.verze}</span>{/if}
		</span>
		<span class="con-kde mono" title={kde}>{kde}</span>
		<span class="con-stav {stavText.c}" title={k.vyznam ?? ''}>{stavText.t}</span>
		{#if k.bezi}
			<button
				class="con-btn stop"
				onclick={() => zastavit(k)}
				disabled={k.stav !== 'bezi' || k.zastavuje}
				title="Ukončí příkaz i procesy, které spustil (Ctrl+C)"
			>
				<Square size={12} /> Zastavit
			</button>
		{/if}
		{#if k.stav === 'konec' && k.zaznam != null}
			<button
				class="con-btn icon"
				onclick={() => stahnoutZaznam(k)}
				title="Stáhnout záznam — uloží celý výstup do Stažených souborů"
				aria-label="Stáhnout záznam"
			>
				<Download size={14} />
			</button>
		{/if}
		<button
			class="con-btn icon"
			onclick={() => vycistitVystup(k)}
			title="Vyčistit výstup (Ctrl+L)"
			aria-label="Vyčistit výstup"
		>
			<Eraser size={14} />
		</button>
		<button class="con-btn icon" onclick={zavrit} title="Zavřít konzoli" aria-label="Zavřít konzoli">
			<X size={15} />
		</button>
	</header>

	{#if potvrdit && k.bezi}
		<div class="con-confirm">
			<span>Příkaz ještě běží. Zavřít konzoli znamená ho zastavit i s procesy, které spustil.</span>
			<button class="con-btn stop" onclick={() => zavritKonzoli(k)} disabled={k.zastavuje}>
				Zastavit a zavřít
			</button>
			<button class="con-btn" onclick={() => (potvrdit = false)}>Nechat běžet</button>
		</div>
	{/if}

	<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
	<div class="con-out mono" bind:this={vystupEl} onscroll={priRolovani} onclick={klikVystup}>
		{#if k.nacita}
			<p class="con-empty">zjišťuji aktualizační příkaz…</p>
		{:else if !k.radky.length && !k.chyba && !k.bezi}
			{#if k.cil?.druh === 'tool' && !k.prikaz}
				<p class="con-empty">
					Pro tenhle nástroj WinSent aktualizační příkaz nemá. Můžeš napsat vlastní — poběží
					přes cmd.exe pod tvým účtem.
				</p>
			{:else if predvyplneny}
				<p class="con-empty">Příkaz je připravený na řádku dole — spustí se, až zmáčkneš Enter.</p>
			{:else}
				<p class="con-empty">
					Napiš příkaz a zmáčkni Enter — poběží přes cmd.exe pod tvým účtem, bez práv správce.
				</p>
			{/if}
		{/if}
		{#each k.radky as r (r.id)}
			<div class="ln {r.druh}" class:err={r.chyba}>{r.text || ' '}</div>
		{/each}
		{#if k.stav === 'bezi' && !k.zastavuje}
			<div class="ln con-spin" role="status" aria-label="příkaz běží">{SNIMKY[snimek]}</div>
		{/if}
		{#if k.chyba}
			<div class="ln err">{k.chyba}</div>
		{/if}
	</div>

	{#if predvyplneny && (k.prikaz?.note || k.prikaz?.skipped?.length)}
		<div class="con-note">
			{#if k.prikaz.note}<p>{k.prikaz.note}</p>{/if}
			{#each k.prikaz.skipped ?? [] as s, n (n)}<p>Přeskočí se {s}</p>{/each}
		</div>
	{/if}

	<div class="con-in" class:bezi={k.bezi}>
		<span class="con-prompt mono" aria-hidden="true">{k.bezi ? '›' : '❯'}</span>
		<input
			class="mono"
			bind:this={vstupEl}
			bind:value={k.vstup}
			onkeydown={klavesy}
			disabled={k.stav === 'startuje' || k.nacita}
			placeholder={k.bezi
				? 'vstup pro běžící příkaz — Enter odešle, Ctrl+C zastaví'
				: 'napiš příkaz a zmáčkni Enter'}
			title={predvyplneny && k.prikaz?.argv?.[0] ? `Spustí ${k.prikaz.argv[0]}` : ''}
			spellcheck="false"
			autocomplete="off"
			aria-label="Příkazový řádek konzole"
		/>
		{#if predvyplneny}
			<span class="con-hint">Enter spustí</span>
		{/if}
	</div>
</section>

<style>
	/* Výrazný rámeček, ať je konzole od detailu jasně oddělená — pořád
	   v barvách tématu a průhledná jako ostatní panely. */
	.con {
		flex: none;
		min-height: 0;
		max-height: calc(100% - 60px);
		display: flex;
		flex-direction: column;
		margin: 0 8px 8px;
		border: 1px solid color-mix(in srgb, var(--accent) 45%, var(--border-strong));
		border-radius: var(--radius-sm);
		box-shadow:
			0 0 0 1px color-mix(in srgb, var(--accent) 12%, transparent),
			inset 0 1px 0 color-mix(in srgb, var(--accent) 25%, transparent);
		background: color-mix(in srgb, var(--bg) 35%, transparent);
		position: relative;
	}
	.con-grip {
		height: 9px;
		margin-top: -5px;
		display: grid;
		place-items: center;
		cursor: ns-resize;
		color: var(--text-faint);
		touch-action: none;
		outline: none;
	}
	.con-grip:hover {
		color: var(--accent);
	}
	.con-head {
		display: flex;
		align-items: center;
		gap: 10px;
		padding: 2px 8px 6px 12px;
		border-bottom: 1px solid var(--border-strong);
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
	.con-kde {
		flex: 1;
		min-width: 0;
		font-size: var(--fs-2xs);
		color: var(--text-faint);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		direction: rtl;
		text-align: left;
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
		padding: 3px 10px;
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
		padding: 3px 5px;
	}
	.con-btn.stop {
		color: var(--danger);
		border-color: color-mix(in srgb, var(--danger) 45%, transparent);
	}
	.con-btn.stop:hover:not(:disabled) {
		color: var(--danger);
		border-color: var(--danger);
	}
	.con-confirm {
		display: flex;
		align-items: center;
		gap: 8px;
		flex-wrap: wrap;
		padding: 6px 12px;
		font-size: var(--fs-sm);
		color: var(--warn);
		border-bottom: 1px solid var(--border-strong);
		background: color-mix(in srgb, var(--warn) 8%, transparent);
	}
	.con-confirm span {
		flex: 1;
		min-width: 200px;
	}
	.con-note p {
		margin: 0;
	}
	.con-note {
		max-height: 110px;
		overflow-y: auto;
		padding: 5px 12px;
		font-size: var(--fs-xs);
		color: var(--text-dim);
		border-top: 1px dashed var(--border);
		line-height: 1.45;
	}
	.con-out {
		flex: 1;
		min-height: 0;
		overflow: auto;
		padding: 8px 12px;
		font-size: var(--fs-xs);
		line-height: 1.5;
		/* Výstup se kopíruje do hlášení chyb a vyhledávání. */
		user-select: text;
		cursor: text;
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
	/* Chybový řádek (hostitel: „npm ERR!", fatal:, kód winget…). */
	.ln.err {
		color: var(--danger);
		background: color-mix(in srgb, var(--danger) 9%, transparent);
		box-shadow: -3px 0 0 var(--danger);
	}
	.ln.in {
		color: var(--text);
	}
	.ln.in::before {
		content: '› ';
		color: var(--text-faint);
	}
	.ln.cmd {
		color: var(--text);
		margin-top: 6px;
	}
	.ln.cmd:first-child {
		margin-top: 0;
	}
	.ln.cmd::before {
		content: '❯ ';
		color: var(--accent);
	}
	.ln.sys:not(.err) {
		color: var(--text-faint);
	}
	.con-in {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 5px 10px 6px 12px;
		border-top: 1px solid var(--border-strong);
	}
	.con-prompt {
		color: var(--accent);
		font-size: var(--fs-md);
	}
	.con-in.bezi .con-prompt {
		color: var(--ok);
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
		opacity: 0.6;
	}
	.con-hint {
		font-size: var(--fs-2xs);
		color: var(--warn);
		white-space: nowrap;
		flex: none;
	}
	.con-stav {
		font-family: var(--font-mono);
		font-size: var(--fs-2xs);
		color: var(--text-faint);
		white-space: nowrap;
		flex: none;
	}
	.ln.con-spin {
		color: var(--accent);
		text-shadow: 0 0 6px color-mix(in srgb, var(--accent) 55%, transparent);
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
