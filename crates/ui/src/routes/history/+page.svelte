<script>
	import { posuvne } from '$lib/posuvne.js';
	// Historie zásahů do systému (audit, SPEC 17.6) — vlastní stránka.
	// Každá akce, kterou Winsent provedl NEBO zamítl, nechává stopu:
	// bezpečnostní model stojí na tom, že to uživatel vidí.
	import { onMount } from 'svelte';
	import { invoke } from '@tauri-apps/api/core';
	import {
		History,
		ShieldCheck,
		ShieldX,
		RotateCcw,
		RefreshCw,
		SquareTerminal,
		Download,
		ChevronRight
	} from 'lucide-svelte';
	import DevZaznam from '$lib/DevZaznam.svelte';
	import { rozbal } from '$lib/rozbal.js';
	import { zapisKodu } from '$lib/devtools.svelte.js';

	let audit = $state([]);
	let loadError = $state('');
	let filter = $state('all'); // all | done | denied | dev
	// Příkazy z Dev tools. Ty si drží okno aplikace, ne služba (běží pod
	// uživatelem), takže se tady jen zařadí podle času mezi audit.
	let dev = $state.raw([]);
	/// Záznam s otevřeným výpisem (id) a co řeklo stažení.
	let otevreny = $state(null);
	let stazeno = $state.raw(null);

	const DRUH = {
		update: 'aktualizace',
		update_all: 'hromadná aktualizace',
		uninstall: 'odinstalace',
		cleanup: 'úklid projektu',
		command: 'příkaz v konzoli'
	};
	const VYSLEDEK = {
		bezi: ['probíhá', 'info'],
		ok: ['hotovo', 'ok'],
		chyba: ['chyba', 'deny'],
		zastaveno: ['zastaveno', 'warn'],
		preruseno: ['přerušeno', 'warn'],
		neznamy: ['výsledek neznámý', '']
	};

	function trvani(ms) {
		const s = Math.round(ms / 1000);
		return s < 60 ? `${s} s` : `${Math.floor(s / 60)} min ${s % 60} s`;
	}

	async function stahnout(id) {
		try {
			stazeno = { id, text: `uloženo: ${await invoke('save_devtool_log', { id })}` };
		} catch (e) {
			stazeno = { id, text: String(e) };
		}
	}

	const actionLabel = {
		startup_toggle: 'startup přepínač',
		kill: 'ukončení procesu',
		test_toggle: 'testovací přepínač',
		test_op: 'testovací operace',
		check_proc: 'kontrola procesu'
	};

	function fmtTs(ts) {
		const d = new Date(ts * 1000);
		return d.toLocaleDateString('cs-CZ') + ' ' + d.toLocaleTimeString('cs-CZ');
	}

	let shown = $derived.by(() => {
		if (filter === 'done') return audit.filter((a) => a.verdict === 'allow');
		if (filter === 'denied') return audit.filter((a) => a.verdict === 'deny');
		const d = dev.map((z) => ({ ts: z.ts, klic: `d${z.id}`, z }));
		if (filter === 'dev') return d;
		// Obojí už je od nejnovějšího; třídění stejné časy nepřehází.
		return [...audit, ...d].toSorted((a, b) => b.ts - a.ts);
	});
	let counts = $derived.by(() => ({
		done: audit.filter((a) => a.verdict === 'allow').length,
		denied: audit.filter((a) => a.verdict === 'deny').length
	}));

	async function load() {
		// Nezávisle na službě: když neběží, historie příkazů se ukáže i tak.
		invoke('query_devtool_history').then(
			(d) => (dev = d),
			() => {}
		);
		try {
			audit = await invoke('query_audit', { limit: 300 });
			loadError = '';
		} catch (e) {
			loadError = String(e);
		}
	}

	onMount(() => {
		load();
		const t = setInterval(load, 10000);
		return () => clearInterval(t);
	});
</script>

<div class="page">
	<header class="head">
		<h1>Historie</h1>
		<span class="sub">co Winsent v systému udělal — a co zamítl</span>
		<div class="seg" use:posuvne>
			<button class:active={filter === 'all'} onclick={() => (filter = 'all')}>
				Vše <i>{audit.length + dev.length}</i>
			</button>
			<button class:active={filter === 'done'} onclick={() => (filter = 'done')}>
				Provedeno <i>{counts.done}</i>
			</button>
			<button class:active={filter === 'denied'} onclick={() => (filter = 'denied')}>
				Zamítnuto <i>{counts.denied}</i>
			</button>
			<button class:active={filter === 'dev'} onclick={() => (filter = 'dev')}>
				Dev tools <i>{dev.length}</i>
			</button>
		</div>
		<button class="refresh" onclick={load} title="Obnovit"><RefreshCw size={15} /></button>
	</header>

	{#if loadError}
		<p class="empty">{loadError}</p>
	{/if}
	{#if audit.length === 0 && dev.length === 0}
		{#if !loadError}
		<div class="empty explain">
			<p><b>Zatím žádné zásahy.</b></p>
			<p>
				Winsent do systému nic nemění sám od sebe. Jakmile něco přepneš nebo ukončíš,
				objeví se to tady — včetně akcí, které bezpečnostní vrstva zamítla a proč.
				Záznamy se nemažou.
			</p>
		</div>
		{/if}
	{:else}
		<ul class="list">
			{#each shown as a (a.klic ?? a.id)}
				{#if a.z}
					{@const z = a.z}
					{@const [text, trida] = VYSLEDEK[z.vysledek] ?? [z.vysledek, '']}
					<li class="row" class:deny={z.vysledek === 'chyba'}>
						<span class="r-icon"><SquareTerminal size={16} /></span>
						<span class="r-main">
							<span class="r-top">
								<span class="r-act">{z.nazev}</span>
								<span class="r-class label-tech">{DRUH[z.druh] ?? z.druh}</span>
								<span class="r-badge {trida}">{text}</span>
								{#if z.kod != null || z.trvani_ms != null}
									<span class="r-rev">
										{[
											z.kod != null && `kód ${zapisKodu(z.kod)}`,
											z.trvani_ms != null && trvani(z.trvani_ms)
										]
											.filter(Boolean)
											.join(' · ')}
									</span>
								{/if}
							</span>
							{#each z.prikazy as p, n (n)}<span class="r-target mono">{p}</span>{/each}
							{#if z.misto}<span class="r-rev mono">{z.misto}</span>{/if}
							{#if z.vyznam}
								<span class={z.vysledek === 'chyba' ? 'r-reason' : 'r-rev'}>{z.vyznam}</span>
							{/if}
							{#if z.vysledek !== 'ok' && otevreny !== z.id}
								{#each z.chyby as ch, n (n)}<span class="r-chyba mono">{ch}</span>{/each}
							{/if}
							{#if z.velikost}
								<span class="r-akce">
									<button
										aria-expanded={otevreny === z.id}
										onclick={() => (otevreny = otevreny === z.id ? null : z.id)}
									>
										<span class="chev" class:dolu={otevreny === z.id}><ChevronRight size={13} /></span>
										Výpis
									</button>
									<button onclick={() => stahnout(z.id)}><Download size={13} /> Stáhnout záznam</button>
									{#if stazeno?.id === z.id}<span class="mono">{stazeno.text}</span>{/if}
								</span>
							{/if}
							{#if otevreny === z.id}<div transition:rozbal><DevZaznam id={z.id} /></div>{/if}
						</span>
						<span class="r-ts mono">{fmtTs(z.ts)}</span>
					</li>
				{:else}
				<li class="row" class:deny={a.verdict === 'deny'}>
					<span class="r-icon">
						{#if a.verdict === 'deny'}
							<ShieldX size={16} />
						{:else}
							<ShieldCheck size={16} />
						{/if}
					</span>
					<span class="r-main">
						<span class="r-top">
							<span class="r-act">{actionLabel[a.action] ?? a.action}</span>
							<span class="r-class label-tech">{a.class}</span>
							{#if a.verdict === 'deny'}
								<span class="r-badge deny">zamítnuto</span>
							{:else if a.outcome === 'ok'}
								<span class="r-badge ok">provedeno</span>
							{:else if a.outcome === 'rolled_back'}
								<span class="r-badge warn">vráceno zpět</span>
							{:else if a.outcome === 'handed'}
								<!-- Odinstalaci převzal launcher (Steam a spol.).
								     Není to selhání, jen se čeká na potvrzení
								     v jeho okně — proto neutrální, ne varovný. -->
								<span class="r-badge info" title="Odinstalaci převzal jiný program a čeká na potvrzení v jeho okně">
									předáno launcheru
								</span>
							{:else if a.outcome === 'running'}
								<span class="r-badge info">probíhá</span>
							{:else if a.outcome === 'failed'}
								<span class="r-badge warn">nepovedlo se</span>
							{:else}
								<span class="r-badge warn">{a.outcome ?? '—'}</span>
							{/if}
						</span>
						<span class="r-target mono">{a.target}</span>
						{#if a.deny_reason}
							<span class="r-reason">{a.deny_reason}</span>
						{/if}
						{#if a.reversible}
							<span class="r-rev"><RotateCcw size={13} /> {a.reversible}</span>
						{/if}
					</span>
					<span class="r-ts mono">{fmtTs(a.ts)}</span>
				</li>
				{/if}
			{/each}
		</ul>
		<p class="note">
			<History size={13} /> Záznamy o zásazích jsou trvalé — retence je nemaže. U příkazů
			z Dev tools se drží posledních 500 a výpisy do 20 MB.
		</p>
	{/if}
</div>

<style>
	.page {
		display: flex;
		flex-direction: column;
		gap: 14px;
		height: 100%;
		min-height: 0;
	}
	.head {
		display: flex;
		align-items: center;
		gap: 12px;
		flex-wrap: wrap;
	}
	.head h1 {
		font-size: 1.2rem;
		font-weight: 600;
	}
	.sub {
		color: var(--text-faint);
		font-size: var(--fs-lg);
	}
	.seg {
		display: flex;
		gap: 2px;
		margin-left: auto;
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		padding: 2px;
		background: var(--surface);
	}
	.seg button {
		background: none;
		border: none;
		color: var(--text-dim);
		font: inherit;
		font-size: var(--fs-sm);
		padding: 4px 10px;
		border-radius: 3px;
		cursor: pointer;
		display: flex;
		align-items: center;
		gap: 6px;
	}
	.seg button i {
		font-style: normal;
		font-family: var(--font-mono);
		font-size: var(--fs-2xs);
		color: var(--text-faint);
	}
	.seg button.active {
		background: var(--surface-hover);
		color: var(--text);
		box-shadow: inset 0 0 0 1px var(--border-strong);
	}
	.refresh {
		background: none;
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		color: var(--text-dim);
		padding: 5px 7px;
		cursor: pointer;
		display: grid;
		place-items: center;
	}
	.refresh:hover {
		color: var(--text);
		border-color: var(--border-strong);
	}

	.list {
		list-style: none;
		margin: 0;
		padding: 0;
		overflow-y: auto;
		min-height: 0;
		flex: 1;
		border: 1px dashed var(--border);
		border-radius: var(--radius);
		background: var(--surface);
	}
	.row {
		display: flex;
		align-items: flex-start;
		gap: 12px;
		padding: 10px 14px;
		border-bottom: 1px dashed var(--border);
	}
	.r-icon {
		color: var(--ok);
		display: grid;
		place-items: center;
		padding-top: 2px;
	}
	.row.deny .r-icon {
		color: var(--danger);
	}
	.r-main {
		display: flex;
		flex-direction: column;
		gap: 3px;
		min-width: 0;
		flex: 1;
	}
	.r-top {
		display: flex;
		align-items: center;
		gap: 8px;
		flex-wrap: wrap;
	}
	.r-act {
		font-size: var(--fs-xl);
	}
	.r-class {
		font-size: var(--fs-3xs);
	}
	.r-badge {
		font-size: var(--fs-2xs);
		text-transform: uppercase;
		letter-spacing: 0.06em;
		border-radius: 999px;
		padding: 1px 8px;
		border: 1px solid var(--border-strong);
		color: var(--text-dim);
	}
	.r-badge.ok {
		color: var(--ok);
		border-color: color-mix(in srgb, var(--ok) 40%, transparent);
	}
	.r-badge.deny {
		color: var(--danger);
		border-color: color-mix(in srgb, var(--danger) 40%, transparent);
	}
	.r-badge.warn {
		color: var(--warn);
		border-color: color-mix(in srgb, var(--warn) 40%, transparent);
	}
	/* Stav, který není ani úspěch, ani problém — jen se ještě čeká. */
	.r-badge.info {
		color: var(--text-dim);
		border-color: color-mix(in srgb, var(--text-dim) 40%, transparent);
	}
	.r-target {
		font-size: var(--fs-sm);
		color: var(--text-dim);
		word-break: break-all;
	}
	.r-reason {
		font-size: var(--fs-sm);
		color: var(--danger);
	}
	.r-rev {
		display: inline-flex;
		align-items: center;
		gap: 5px;
		font-size: var(--fs-xs);
		color: var(--text-faint);
	}
	.r-chyba {
		font-size: var(--fs-xs);
		color: var(--danger);
		background: color-mix(in srgb, var(--danger) 9%, transparent);
		padding: 0 6px;
		word-break: break-word;
	}
	.r-akce {
		display: flex;
		align-items: center;
		gap: 12px;
		flex-wrap: wrap;
		font-size: var(--fs-xs);
		color: var(--text-faint);
	}
	.r-akce button {
		display: inline-flex;
		align-items: center;
		gap: 4px;
		padding: 0;
		background: none;
		border: none;
		font: inherit;
		font-size: var(--fs-sm);
		color: var(--text-dim);
		cursor: pointer;
	}
	.r-akce button:hover {
		color: var(--text);
	}
	.chev {
		display: grid;
		transition: transform 0.12s;
	}
	.chev.dolu {
		transform: rotate(90deg);
	}
	.r-ts {
		font-size: var(--fs-xs);
		color: var(--text-faint);
		white-space: nowrap;
	}
	.note {
		display: flex;
		align-items: center;
		gap: 6px;
		font-size: var(--fs-sm);
		color: var(--text-faint);
	}
	.empty {
		color: var(--text-faint);
		font-size: var(--fs-xl);
		padding: 18px;
	}
	.empty.explain {
		max-width: 640px;
		line-height: 1.55;
	}
	.empty.explain p {
		margin: 0 0 10px;
	}
	.mono {
		font-family: var(--font-mono);
	}
</style>
