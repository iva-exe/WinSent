<script>
	// Test rychlosti připojení nahoře v Connection. Měří Rust
	// (rychlost.rs) proti serverům LibreSpeed; tady se jen kreslí.
	// Spouští se výhradně kliknutím a odchodem ze stránky končí.
	import { onMount } from 'svelte';
	import { invoke } from '@tauri-apps/api/core';
	import { ArrowDown, ArrowUp, Server, Square } from 'lucide-svelte';
	import { cislo, fmtObjem } from '$lib/barvy.js';
	import { dilky, fmtMbit, krivka, poloha } from '$lib/rychlost.js';

	const KLIC = 'winsent.rychlost.posledni';
	const BEZI = ['servery', 'ping', 'down', 'up'];
	const POPIS = {
		servery: 'Hledám server',
		ping: 'Měřím odezvu',
		down: 'Stahování',
		up: 'Odesílání'
	};

	let stav = $state(null);
	let bezi = $state(false);
	let chyba = $state('');
	let posledni = $state(nacti());

	let servery = $state(null);
	let hledam = $state(false);
	let vybrany = $state('');

	let casovac = null;
	let zije = true;

	function nacti() {
		try {
			const v = JSON.parse(localStorage.getItem(KLIC) ?? 'null');
			return typeof v?.ts === 'number' ? v : null;
		} catch {
			return null;
		}
	}

	async function start() {
		bezi = true;
		chyba = '';
		stav = null;
		try {
			await invoke('rychlost_start', { server: vybrany ? Number(vybrany) : null });
		} catch (e) {
			bezi = false;
			chyba = String(e);
			return;
		}
		// Odchod ze stránky dřív, než se test stihl rozběhnout.
		if (zije) sleduj();
		else invoke('rychlost_stop');
	}

	async function sleduj() {
		clearTimeout(casovac);
		if (!document.hidden) {
			let s;
			try {
				s = await invoke('rychlost_stav');
			} catch (e) {
				s = { faze: 'chyba', chyba: String(e) };
			}
			if (!zije) return;
			if (!BEZI.includes(s.faze)) return konec(s);
			stav = s;
		}
		casovac = setTimeout(sleduj, document.hidden ? 1000 : 100);
	}

	function konec(s) {
		bezi = false;
		if (s.faze === 'chyba') chyba = s.chyba;
		stav = s.faze === 'hotovo' ? s : null;
		if (!stav) return;
		posledni = {
			ts: Date.now(),
			down: s.down_mbps,
			up: s.up_mbps,
			ping: s.ping_ms,
			server: s.server?.jmeno ?? ''
		};
		try {
			localStorage.setItem(KLIC, JSON.stringify(posledni));
		} catch {
			/* bez uložení zůstane výsledek jen na obrazovce */
		}
	}

	async function najdiServery() {
		hledam = true;
		chyba = '';
		try {
			servery = await invoke('rychlost_servery');
		} catch (e) {
			chyba = String(e);
		}
		hledam = false;
	}

	onMount(() => () => {
		zije = false;
		clearTimeout(casovac);
		if (bezi) invoke('rychlost_stop');
	});

	let faze = $derived(bezi ? (stav?.faze ?? 'servery') : '');
	let meri = $derived(faze === 'down' || faze === 'up');
	let ted = $derived(meri ? (stav?.ted_mbps ?? 0) : 0);
	let barva = $derived(faze === 'up' ? 'var(--net-up)' : 'var(--net-down)');
	let d = $derived(dilky(Math.max(0, ...(stav?.graf_down ?? []), ...(stav?.graf_up ?? []))));
	let p = $derived(poloha(ted, d));

	// Budík: oblouk 240°, nula vlevo dole.
	const R = 84;
	const bod = (cast, r) => {
		const u = ((150 + cast * 240) * Math.PI) / 180;
		return [110 + r * Math.cos(u), 110 + r * Math.sin(u)];
	};
	const oblouk = (() => {
		const [a, b] = [bod(0, R), bod(1, R)];
		return `M${a[0]} ${a[1]}A${R} ${R} 0 1 1 ${b[0]} ${b[1]}`;
	})();

	// Typická délka průběhu ve vzorcích; delší se smrskne.
	const VZORKU = { down: 100, up: 115 };

	const cas = (ts) =>
		new Date(ts).toLocaleString('cs-CZ', { day: 'numeric', month: 'numeric', hour: 'numeric', minute: '2-digit' });
</script>

{#snippet smer(klic, nazev, Ikona, hodnota, body, odezva)}
	<div class="smer {klic}" class:ceka={hodnota == null && faze !== klic}>
		<span class="label-tech"><Ikona size={13} /> {nazev}</span>
		<span class="cislo">{fmtMbit(hodnota)}<small>Mb/s</small></span>
		<svg viewBox="0 0 200 40" preserveAspectRatio="none" aria-hidden="true">
			<path d={krivka(body, 200, 40, faze === klic ? VZORKU[klic] : 0)} />
		</svg>
		<span class="pod">{odezva == null ? '' : `odezva při zátěži ${cislo(odezva)} ms`}</span>
	</div>
{/snippet}

<section class="test">
	<div class="budik">
		{#if bezi}
			<svg viewBox="0 0 220 190" role="img" aria-label="{POPIS[faze]} {meri ? `${fmtMbit(ted)} Mb/s` : ''}">
				<path class="draha" d={oblouk} />
				<path class="plni" d={oblouk} pathLength="1" style:stroke={barva} style:stroke-dashoffset={1 - p} style:opacity={p > 0.002 ? 1 : 0} />
				{#each d as v, i (v)}
					{@const [x, y] = bod(i / (d.length - 1), R - 19)}
					<text {x} y={y + 3}>{v}</text>
				{/each}
				<g class="rucicka" class:klid={!meri} style:transform="rotate({p * 240 - 120}deg)">
					<path d="M107.6 110L109.3 60h1.4L112.4 110z" />
				</g>
			</svg>
			<div class="ted">
				{#if meri}
					<b>{fmtMbit(ted)}</b><span>Mb/s</span>
				{:else}
					<span class="hledam">{POPIS[faze]}…</span>
				{/if}
			</div>
			<button class="v-btn" onclick={() => invoke('rychlost_stop')}><Square size={12} /> Zastavit</button>
		{:else}
			<button class="start" onclick={start}>{stav ? 'Znovu' : 'Start'}</button>
			<span class="pod">Přenese stovky MB až jednotky GB.</span>
		{/if}
	</div>

	<div class="vysledky">
		<div class="smery">
			{@render smer('down', 'Stahování', ArrowDown, faze === 'down' ? ted : stav?.down_mbps, stav?.graf_down ?? [], stav?.ping_down_ms)}
			{@render smer('up', 'Odesílání', ArrowUp, faze === 'up' ? ted : stav?.up_mbps, stav?.graf_up ?? [], stav?.ping_up_ms)}
		</div>
		<div class="udaje">
			<span><i>Odezva</i> <b>{cislo(stav?.ping_ms, 1)}</b> ms</span>
			<span title="O kolik se odezva mezi dotazy liší"><i>Kolísání</i> <b>{cislo(stav?.jitter_ms, 1)}</b> ms</span>
			{#if stav?.preneseno}<span><i>Přeneseno</i> <b>{fmtObjem(stav.preneseno)}</b></span>{/if}
		</div>
		<div class="server">
			<Server size={14} />
			{#if servery && !bezi}
				<select aria-label="Server" bind:value={vybrany}>
					<option value="">Nejbližší: {servery[0].jmeno}</option>
					{#each servery as s (s.id)}
						<option value={String(s.id)}>{s.jmeno} · {cislo(s.ping_ms)} ms</option>
					{/each}
				</select>
			{:else}
				<span>{stav?.server?.jmeno ?? 'Nejbližší server LibreSpeed'}</span>
				{#if !bezi}
					<button class="v-btn" disabled={hledam} onclick={najdiServery}>{hledam ? 'Hledám…' : 'Vybrat jiný'}</button>
				{/if}
			{/if}
		</div>
		{#if chyba}
			<p class="stav-chyba">{chyba}</p>
		{:else if posledni && !bezi && !stav}
			<p class="stav-prazdno">
				Naposledy {cas(posledni.ts)}: {fmtMbit(posledni.down)} / {fmtMbit(posledni.up)} Mb/s, odezva {cislo(posledni.ping, 1)} ms
			</p>
		{/if}
	</div>
</section>

<style>
	.test {
		display: grid;
		grid-template-columns: 250px minmax(0, 1fr);
		gap: 26px;
		align-items: center;
		padding: 16px 20px;
		border: 1px solid var(--border);
		border-radius: var(--radius-lg);
		margin-bottom: 16px;
		background: var(--surface);
	}

	/* ── budík ── */
	.budik {
		position: relative;
		display: flex;
		flex-direction: column;
		align-items: center;
		justify-content: center;
		gap: 12px;
		height: 236px;
		text-align: center;
	}
	.budik > svg {
		width: 220px;
		height: 190px;
		flex: none;
	}
	.draha,
	.plni {
		fill: none;
		stroke: var(--surface-hover);
		stroke-width: 12;
	}
	.plni {
		stroke-dasharray: 1;
		transition: stroke-dashoffset 140ms linear;
	}
	text {
		fill: var(--text-dim);
		font-family: var(--font-mono);
		font-size: 9.5px;
		text-anchor: middle;
	}
	.rucicka {
		fill: var(--text);
		transform-origin: 110px 110px;
		transition: transform 140ms linear;
	}
	.rucicka.klid {
		opacity: 0.35;
	}
	.ted {
		position: absolute;
		top: 134px;
		left: 0;
		right: 0;
		display: flex;
		flex-direction: column;
		align-items: center;
		font-size: var(--fs-xs);
		color: var(--text-dim);
	}
	.ted b {
		font-size: 1.7rem;
		font-weight: 600;
		line-height: 1.1;
		color: var(--text);
		font-variant-numeric: tabular-nums;
	}
	.hledam {
		padding-top: 10px;
		font-size: var(--fs-sm);
	}
	.start {
		width: 148px;
		height: 148px;
		border: 2px solid var(--net-down);
		border-radius: 50%;
		background: none;
		color: var(--text);
		font: inherit;
		font-size: 1.45rem;
		font-weight: 600;
		cursor: pointer;
		transition: background 140ms ease-out;
	}
	.start:hover {
		background: color-mix(in srgb, var(--net-down) 14%, transparent);
	}

	/* ── výsledky ── */
	.vysledky {
		display: flex;
		flex-direction: column;
		gap: 14px;
		min-width: 0;
	}
	.smery {
		display: grid;
		grid-template-columns: 1fr 1fr;
		gap: 22px;
	}
	.smer {
		display: flex;
		flex-direction: column;
		min-width: 0;
	}
	.smer.down {
		--barva: var(--net-down);
	}
	.smer.up {
		--barva: var(--net-up);
	}
	.smer .label-tech {
		display: flex;
		align-items: center;
		gap: 5px;
		color: var(--barva);
	}
	.cislo {
		font-size: 2.3rem;
		font-weight: 600;
		line-height: 1.25;
		font-variant-numeric: tabular-nums;
		white-space: nowrap;
	}
	.cislo small {
		margin-left: 7px;
		font-size: var(--fs-md);
		font-weight: 400;
		color: var(--text-dim);
	}
	.ceka .cislo {
		color: var(--text-faint);
	}
	.smer svg {
		width: 100%;
		height: 40px;
		border-bottom: 1px solid var(--border);
	}
	.smer path {
		fill: none;
		stroke: var(--barva);
		stroke-width: 1.6;
		vector-effect: non-scaling-stroke;
	}
	.pod {
		min-height: 1.45em;
		font-size: var(--fs-xs);
		color: var(--text-dim);
	}
	.smer .pod {
		margin-top: 5px;
	}
	.udaje {
		display: flex;
		flex-wrap: wrap;
		gap: 4px 22px;
		font-size: var(--fs-md);
		color: var(--text-dim);
	}
	.udaje i {
		font-style: normal;
	}
	.udaje b {
		font-weight: 600;
		color: var(--text);
		font-variant-numeric: tabular-nums;
	}
	.server {
		display: flex;
		align-items: center;
		gap: 9px;
		min-height: 32px;
		font-size: var(--fs-sm);
		color: var(--text-dim);
	}
	select {
		min-width: 0;
		max-width: 380px;
		padding: 4px 6px;
		border: 1px solid var(--border-strong);
		border-radius: var(--radius-sm);
		background: var(--raised);
		color: var(--text);
		font: inherit;
	}
	.v-btn {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		padding: 5px 12px;
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		background: var(--surface);
		color: var(--text-dim);
		font: inherit;
		font-size: var(--fs-sm);
		cursor: pointer;
		white-space: nowrap;
	}
	.v-btn:hover:not(:disabled) {
		background: var(--surface-hover);
		color: var(--text);
	}
</style>
