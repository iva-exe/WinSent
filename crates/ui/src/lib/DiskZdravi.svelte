<script>
	// Zdraví vybraného disku (Disks & Files): verdikt, životnost, teplota,
	// nákres oddílů, grafy a tabulka SMART. Jen čtení — hodnoty posílá
	// služba hotové, stránka si o disk neříká.
	import { onMount } from 'svelte';
	import { invoke } from '@tauri-apps/api/core';
	import { CircleCheck, TriangleAlert, CircleX, CircleHelp, Eye, EyeOff, Moon } from 'lucide-svelte';
	import SadaGrafu from '$lib/SadaGrafu.svelte';
	import { Osa } from '$lib/osa.svelte.js';
	import { barvaStavu, barvaTeploty, barvaZaplneni } from '$lib/barvy.js';
	import { cislo, dobaBehu, druhTeploty, fmtDisk, mezTeploty, radkyAta, radkyNvme, stavDisku } from '$lib/smart.js';

	let { d, volumes = [] } = $props();

	const DEN = 86400;
	const DNI = 30;

	const stav = $derived(stavDisku(d));
	const Ikona = $derived({ ok: CircleCheck, warn: TriangleAlert, bad: CircleX }[stav.trida] ?? CircleHelp);
	const ma = $derived(d.zmereno_ts != null);
	const zivot = $derived(d.used_pct == null ? null : Math.max(0, 100 - d.used_pct));

	// ── teploměr: od 20 °C kousek za mez ─────────────────────────────
	const mez = $derived(mezTeploty(d));
	const naOse = (c) => Math.min(100, Math.max(0, ((c - 20) / (mez + 10 - 20)) * 100));

	const dlazdice = $derived(
		[
			['V provozu', d.power_on_hours == null ? null : `${cislo(d.power_on_hours)} h`, dobaBehu(d.power_on_hours)],
			['Zapnutí', d.zapnuti == null ? null : cislo(d.zapnuti), ''],
			['Zapsáno', d.zapsano == null ? null : fmtDisk(d.zapsano), 'za celý život'],
			['Přečteno', d.precteno == null ? null : fmtDisk(d.precteno), 'za celý život'],
			['Nečekaná vypnutí', d.nahla_vypnuti == null ? null : cislo(d.nahla_vypnuti), 'bez proudu'],
			['Otáčky', d.otacky == null ? null : cislo(d.otacky), 'za minutu']
		].filter((x) => x[1] != null)
	);

	// ── nákres oddílů ────────────────────────────────────────────────
	const DRUHY = { data: 'Data', EFI: 'Zavaděč (EFI)', vyhrazený: 'Vyhrazeno pro Windows', obnovení: 'Obnovení Windows' };
	const oddily = $derived.by(() => {
		const out = [];
		let konec = 0;
		const mezera = (od, po) => {
			// Zarovnání mezi oddíly (jednotky MB) volné místo není.
			if (po - od > 100e6) out.push({ klic: `m${od}`, druh: 'mezera', nazev: 'Nepřidělené místo', delka: po - od });
		};
		for (const o of d.oddily) {
			mezera(konec, o.zacatek);
			const v = o.pismeno && volumes.find((v) => v.letter === o.pismeno);
			const plno = v?.total_bytes ? ((v.total_bytes - v.free_bytes) / v.total_bytes) * 100 : null;
			out.push({
				klic: o.zacatek,
				druh: o.druh,
				pismeno: o.pismeno,
				nazev: o.pismeno ? v?.label || 'Místní disk' : (DRUHY[o.druh] ?? `Oddíl: ${o.druh}`),
				delka: o.delka,
				plno,
				fs: v?.fs
			});
			konec = Math.max(konec, o.zacatek + o.delka);
		}
		if (out.length) mezera(konec, d.velikost);
		return out;
	});

	// ── grafy za 24 h ────────────────────────────────────────────────
	const osa = new Osa(DEN);
	let pinned = $state(null);
	let ted = $state(Math.floor(Date.now() / 1000));
	// index disku → { ts, v } a { ts, r, w }
	let teploty = $state.raw({});
	let provoz = $state.raw({});
	let dny = $state.raw([]);
	let zije = true;
	let bezi = false;
	let dnyKdy = 0;

	/// Připojí nové body za dosavadní a zahodí starší než den.
	function dopln(stare, klic, t0, body) {
		const s = stare[klic] ?? { ts: [], a: [], b: [] };
		const od = s.ts.findIndex((t) => t >= ted - DEN);
		const po = s.ts.findIndex((t) => t >= t0);
		const vyrez = (p) => p.slice(od < 0 ? p.length : od, po < 0 ? p.length : po);
		return {
			ts: [...vyrez(s.ts), ...body.map((x) => x[0])],
			a: [...vyrez(s.a), ...body.map((x) => x[1])],
			b: [...vyrez(s.b), ...body.map((x) => x[2] ?? null)]
		};
	}
	const posledni = (o) => Math.max(0, ...Object.values(o).map((s) => s.ts.at(-1) ?? 0));

	async function nacti() {
		if (document.hidden || bezi || !zije) return;
		bezi = true;
		ted = Math.floor(Date.now() / 1000);
		try {
			const t0 = Math.max(posledni(teploty) - 60, ted - DEN);
			const t = await invoke('query_teploty', { from: t0, to: ted });
			const nove = { ...teploty };
			for (const [i, body] of t.disky) nove[i] = dopln(teploty, i, t0, body);

			const p0 = Math.max(posledni(provoz) - 15, ted - DEN);
			const po = {};
			for (const [ts, i, r, w] of await invoke('query_disk_history', { from: p0, to: ted }))
				(po[i] ??= []).push([ts, r, w]);
			const novy = { ...provoz };
			for (const i in po) novy[i] = dopln(provoz, i, p0, po[i]);
			// Oboje naráz: sada grafů se staví podle toho, který je poslední.
			teploty = nove;
			provoz = novy;

			if (ted - dnyKdy > 600) {
				const posunS = -new Date().getTimezoneOffset() * 60;
				const dnes = Math.floor((ted + posunS) / DEN) * DEN - posunS;
				dny = await invoke('query_disk_dny', { from: dnes - (DNI - 1) * DEN, posunS });
				dnyOd = dnes - (DNI - 1) * DEN;
				dnyKdy = ted;
			}
		} catch {
			/* služba mimo — křivky zůstanou, jak byly */
		}
		bezi = false;
	}

	onMount(() => {
		nacti();
		const t = setInterval(nacti, 30_000);
		document.addEventListener('visibilitychange', nacti);
		return () => {
			zije = false;
			clearInterval(t);
			document.removeEventListener('visibilitychange', nacti);
		};
	});

	const grafy = $derived.by(() => {
		const out = [];
		const t = teploty[d.index];
		if (t?.ts.length) out.push({ id: 'temp', nazev: 'Teplota', mode: 'temp', ts: t.ts, values: t.a });
		const p = provoz[d.index];
		if (p?.ts.length)
			out.push({ id: 'provoz', nazev: 'Provoz', mode: 'net', ts: p.ts, values: p.a, values2: p.b, popisky: ['čtení', 'zápis'] });
		return out;
	});

	// ── po dnech ─────────────────────────────────────────────────────
	let dnyOd = $state(0);
	let najety = $state(null);
	const sloupce = $derived.by(() => {
		if (!dnyOd) return [];
		const podle = new Map(dny.filter((x) => x[1] === d.index).map((x) => [x[0], x]));
		return Array.from({ length: DNI }, (_, i) => {
			const x = podle.get(dnyOd + i * DEN);
			return { ts: dnyOd + i * DEN, r: x?.[2] ?? null, w: x?.[3] ?? null };
		});
	});
	const vrchol = $derived(Math.max(1, ...sloupce.map((s) => Math.max(s.r ?? 0, s.w ?? 0))));
	const zmerene = $derived(sloupce.filter((s) => s.w != null));
	const prumer = $derived(zmerene.length ? zmerene.reduce((a, s) => a + s.w, 0) / zmerene.length : 0);
	const datum = (ts) => new Date((ts + 43200) * 1000).toLocaleDateString('cs-CZ', { day: 'numeric', month: 'numeric' });
	const ukaz = $derived(najety == null ? null : sloupce[najety]);

	// ── tabulka a popis ──────────────────────────────────────────────
	const ata = $derived(d.atributy.length > 0);
	const radky = $derived(!ma ? [] : ata ? radkyAta(d) : radkyNvme(d));

	let ukazSeriove = $state(false);
	const popis = $derived(
		[
			['Připojení', d.rozhrani || d.sbernice, d.rozhrani_max && d.rozhrani !== d.rozhrani_max ? `umí ${d.rozhrani_max}` : ''],
			['Kapacita', fmtDisk(d.velikost), ''],
			['Firmware', d.firmware, ''],
			['Norma', d.norma, ''],
			['Tabulka oddílů', d.gpt == null ? '' : d.gpt ? 'GPT' : 'MBR', ''],
			['Umí', d.funkce.join(' · '), '']
		].filter((x) => x[1])
	);

	/// Disk v klidu se neměří (nebudí se); po dvou minutách to říct.
	const stare = $derived(
		ma && ted - d.zmereno_ts > 120
			? new Date(d.zmereno_ts * 1000).toLocaleTimeString('cs-CZ', { hour: '2-digit', minute: '2-digit' })
			: null
	);
</script>

<div class="zdravi">
	<!-- ── Verdikt ── -->
	<section class="card verdikt">
		<div class="stav" style:color={stav.trida ? barvaStavu(stav.trida) : null}>
			<Ikona size={34} strokeWidth={1.6} />
			<div>
				<b>{d.stav ? stav.text : d.spi ? 'disk spí' : 'stav neznámý'}</b>
				{#if d.duvody.length}
					<ul>
						{#each d.duvody as x (x)}<li>{x}</li>{/each}
					</ul>
					{#if stav.trida === 'bad'}<span>Zálohuj data, dokud to jde.</span>{/if}
				{:else}
					<span>{d.stav ? 'disk nehlásí žádný problém' : d.bez_smart || 'nebudí se, údaje přijdou po probuzení'}</span>
				{/if}
				{#if stare}
					<span class="klid"><Moon size={12} /> {d.stav && d.bez_smart ? d.bez_smart + ', ' : d.spi ? 'spí, ' : d.stav ? 'v klidu, ' : ''}hodnoty z {stare}</span>
				{/if}
			</div>
		</div>

		{#if zivot != null}
			<div class="kruh" title="Odhad výrobce podle zapsaných dat">
				<svg viewBox="0 0 80 80" aria-hidden="true">
					<circle cx="40" cy="40" r="34" pathLength="100" />
					<circle
						class="plni"
						cx="40"
						cy="40"
						r="34"
						pathLength="100"
						stroke-dasharray="{zivot} 100"
						style:stroke={barvaStavu(zivot <= 0 ? 'bad' : zivot <= 20 ? 'warn' : 'ok')}
					/>
				</svg>
				<div><b class="mono">{zivot} %</b><span class="label-tech">životnosti</span></div>
			</div>
		{/if}

		{#if d.temp_c != null}
			<div class="teplo">
				<div class="t-hlava">
					<span class="label-tech">teplota</span>
					<b class="mono" style:color={barvaTeploty(d.temp_c, druhTeploty(d))}>{d.temp_c} °C</b>
				</div>
				<div class="t-osa">
					<i
						class="t-plni"
						style:width="{naOse(d.temp_c)}%"
						style:background={barvaTeploty(d.temp_c, druhTeploty(d))}
					></i>
					{#if d.temp_nejvyssi != null}
						<i class="t-znak" style:left="{naOse(d.temp_nejvyssi)}%" title="Nejvyšší, kterou disk zažil"></i>
					{/if}
					<i class="t-znak mez" style:left="{naOse(mez)}%"></i>
				</div>
				<div class="t-popis mono">
					<span>{d.temp_nejvyssi != null ? `nejvíc zažil ${d.temp_nejvyssi} °C` : ''}</span>
					<span>{d.temp_mez != null ? 'mez výrobce' : 'horko od'} {mez} °C</span>
				</div>
			</div>
		{/if}
	</section>

	{#if dlazdice.length}
		<div class="dlazdice">
			{#each dlazdice as [nazev, hodnota, pod] (nazev)}
				<div class="dl">
					<span class="label-tech">{nazev}</span>
					<b class="mono">{hodnota}</b>
					{#if pod}<span class="pod">{pod}</span>{/if}
				</div>
			{/each}
		</div>
	{/if}

	<!-- ── Nákres oddílů ── -->
	{#if oddily.length}
		<section class="card">
			<span class="label-tech">// rozdělení disku</span>
			<div class="nakres">
				{#each oddily as o (o.klic)}
					<div
						class="odd"
						class:mezera={o.druh === 'mezera'}
						class:maly={o.delka / d.velikost < 0.08}
						style:flex-grow={o.delka / d.velikost}
						title="{o.pismeno ? o.pismeno + ': ' : ''}{o.nazev} · {fmtDisk(o.delka)}"
					>
						{#if o.plno != null}
							<i style:width="{o.plno}%" style:background={barvaZaplneni(o.plno)}></i>
						{/if}
						<span class="mono">{o.pismeno ? `${o.pismeno}:` : ''}</span>
						<em>{fmtDisk(o.delka)}</em>
					</div>
				{/each}
			</div>
			<ul class="legenda">
				{#each oddily as o (o.klic)}
					<li>
						{#if o.pismeno}<b class="mono">{o.pismeno}:</b>{/if}
						{o.nazev}
						<span class="mono">{fmtDisk(o.delka)}{o.fs ? ` · ${o.fs}` : ''}{o.plno != null ? ` · plné z ${o.plno.toFixed(0)} %` : ''}</span>
					</li>
				{/each}
			</ul>
		</section>
	{/if}

	<!-- ── Grafy ── -->
	{#if grafy.length}
		<section class="card">
			<span class="label-tech">// posledních 24 hodin</span>
			<div class="grafy">
				<SadaGrafu {grafy} {osa} {ted} {pinned} vyska={110} onpin={(t) => (pinned = t)} />
			</div>
		</section>
	{/if}

	{#if zmerene.length}
		<section class="card">
			<div class="hlava">
				<span class="label-tech">// po dnech, {DNI} dní</span>
				<span class="cteni mono">
					{#if ukaz}
						<span>{datum(ukaz.ts)}</span>
						{#if ukaz.w == null}
							<span>neměřeno</span>
						{:else}
							<span class="r">čtení {fmtDisk(ukaz.r)}</span>
							<span class="w">zápis {fmtDisk(ukaz.w)}</span>
						{/if}
					{:else}
						<span class="w">zápis průměrně ~{fmtDisk(prumer)} denně</span>
					{/if}
				</span>
			</div>
			<!-- Nahoru čtení, dolů zápis, obojí ve stejném měřítku. -->
			<!-- svelte-ignore a11y_no_static_element_interactions -->
			<div class="dny" onpointerleave={() => (najety = null)}>
				{#each sloupce as s, i (s.ts)}
					<div class="den" class:najety={najety === i} onpointerenter={() => (najety = i)}>
						<span class="nahoru"><i class="r" style:height="{((s.r ?? 0) / vrchol) * 100}%"></i></span>
						<span class="dolu"><i class="w" style:height="{((s.w ?? 0) / vrchol) * 100}%"></i></span>
					</div>
				{/each}
			</div>
			<div class="dny-osa mono">
				<span>{datum(sloupce[0].ts)}</span><span>{datum(sloupce[15].ts)}</span><span>dnes</span>
			</div>
		</section>
	{/if}

	<!-- ── SMART ── -->
	{#if radky.length}
		<section class="card">
			<span class="label-tech">// smart</span>
			<div class="tab-obal">
				<table>
					<thead>
						<tr>
							{#if ata}
								<th>ID</th><th class="l">Údaj</th><th>Hodnota</th><th>Nejhorší</th><th>Mez</th><th>Naměřeno</th>
							{:else}
								<th class="l">Údaj</th><th>Naměřeno</th>
							{/if}
						</tr>
					</thead>
					<tbody>
						{#each radky as r (r.id ?? r.nazev)}
							<tr class={r.stav}>
								{#if ata}<td class="mono id">{r.id}</td>{/if}
								<td class="l" title={r.popis || null}>
									{#if r.stav !== 'ok'}<TriangleAlert size={13} />{/if}
									{r.nazev}
									{#if r.popis}<span class="vysvetli">{r.popis}</span>{/if}
								</td>
								{#if ata}
									<td class="mono">{r.hodnota}</td>
									<td class="mono">{r.nejhorsi}</td>
									<td class="mono">{r.prah ?? '—'}</td>
									<td class="mono raw" title="hex {r.hex}">{r.raw}</td>
								{:else}
									<td class="mono raw">{r.hodnota}</td>
								{/if}
							</tr>
						{/each}
					</tbody>
				</table>
			</div>
			{#if ata}<p class="note">Hodnota a Nejhorší klesají směrem k Mezi. Pod ní výrobce čeká potíže.</p>{/if}
		</section>
	{/if}

	<!-- ── O disku ── -->
	<section class="card">
		<span class="label-tech">// o disku</span>
		<dl>
			{#each popis as [k, v, pozn] (k)}
				<div><dt>{k}</dt><dd>{v}{#if pozn}<span class="warn"> · {pozn}</span>{/if}</dd></div>
			{/each}
			{#if d.seriove}
				<div>
					<dt>Sériové číslo</dt>
					<dd class="mono">
						{ukazSeriove ? d.seriove : '••••••••'}
						<button
							onclick={() => (ukazSeriove = !ukazSeriove)}
							title={ukazSeriove ? 'Skrýt' : 'Ukázat'}
							aria-label={ukazSeriove ? 'Skrýt sériové číslo' : 'Ukázat sériové číslo'}
						>
							{#if ukazSeriove}<EyeOff size={14} />{:else}<Eye size={14} />{/if}
						</button>
					</dd>
				</div>
			{/if}
		</dl>
	</section>
</div>

<style>
	.zdravi {
		display: flex;
		flex-direction: column;
		gap: 14px;
	}
	.card {
		border: 1px dashed var(--border);
		border-radius: var(--radius);
		background: var(--surface);
		padding: 14px 16px;
	}
	.mono {
		font-family: var(--font-mono);
		font-variant-numeric: tabular-nums;
	}

	/* Verdikt */
	.verdikt {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 18px 36px;
	}
	.stav {
		display: flex;
		align-items: center;
		gap: 14px;
		flex: 1 1 260px;
		color: var(--text-dim);
	}
	.stav :global(svg) {
		flex: none;
	}
	.stav b {
		display: block;
		font-size: 1.2rem;
		font-weight: 600;
	}
	.stav b::first-letter {
		text-transform: uppercase;
	}
	.stav ul {
		margin: 3px 0 0;
		padding: 0;
		list-style: none;
		font-size: var(--fs-lg);
		color: var(--text);
	}
	.stav span {
		display: block;
		font-size: var(--fs-md);
		color: var(--text-dim);
	}
	.stav .klid {
		display: flex;
		align-items: center;
		gap: 5px;
		margin-top: 3px;
		font-size: var(--fs-xs);
		color: var(--text-faint);
	}
	.kruh {
		position: relative;
		width: 100px;
		height: 100px;
		flex: none;
	}
	.kruh svg {
		width: 100%;
		height: 100%;
		transform: rotate(-90deg);
	}
	.kruh circle {
		fill: none;
		stroke: var(--surface-hover);
		stroke-width: 6;
	}
	.kruh .plni {
		transition: stroke-dasharray 160ms ease-out;
	}
	.kruh div {
		position: absolute;
		inset: 0;
		display: flex;
		flex-direction: column;
		align-items: center;
		justify-content: center;
	}
	.kruh b {
		font-size: var(--fs-2xl);
		font-weight: 500;
	}
	.kruh .label-tech {
		font-size: var(--fs-3xs);
		letter-spacing: 0;
		color: var(--text-dim);
	}
	.teplo {
		flex: 1 1 240px;
		max-width: 380px;
	}
	.t-hlava {
		display: flex;
		justify-content: space-between;
		align-items: baseline;
	}
	.t-hlava b {
		font-size: var(--fs-2xl);
		font-weight: 500;
	}
	.t-osa {
		position: relative;
		height: 7px;
		margin: 7px 0;
		border-radius: 4px;
		background: var(--surface-hover);
	}
	.t-plni {
		position: absolute;
		inset: 0 auto 0 0;
		border-radius: 4px;
		transition: width 160ms ease-out;
	}
	.t-znak {
		position: absolute;
		top: -3px;
		bottom: -3px;
		width: 2px;
		margin-left: -1px;
		background: var(--text-dim);
	}
	.t-znak.mez {
		background: var(--danger);
	}
	.t-popis {
		display: flex;
		justify-content: space-between;
		gap: 12px;
		font-size: var(--fs-3xs);
		color: var(--text-faint);
	}

	/* Dlaždice */
	.dlazdice {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(130px, 1fr));
		gap: 10px;
	}
	.dl {
		display: flex;
		flex-direction: column;
		gap: 2px;
		padding: 10px 14px;
		border: 1px dashed var(--border);
		border-radius: var(--radius);
		background: var(--surface);
		min-width: 0;
	}
	.dl b {
		font-size: 1.15rem;
		font-weight: 500;
		white-space: nowrap;
	}
	.pod {
		font-size: var(--fs-xs);
		color: var(--text-faint);
	}

	/* Nákres oddílů */
	.nakres {
		display: flex;
		gap: 3px;
		height: 54px;
		margin: 10px 0;
	}
	.odd {
		position: relative;
		flex: 1 1 0;
		min-width: 9px;
		overflow: hidden;
		border: 1px solid var(--border-strong);
		border-radius: var(--radius-sm);
		background: var(--panel);
		padding: 7px 10px;
		display: flex;
		flex-direction: column;
		justify-content: space-between;
		line-height: 1.1;
	}
	.odd i {
		position: absolute;
		inset: 0 auto 0 0;
		opacity: 0.22;
	}
	.odd span,
	.odd em {
		position: relative;
		white-space: nowrap;
	}
	.odd em {
		font-style: normal;
		font-size: var(--fs-xs);
		color: var(--text-dim);
	}
	.odd.maly {
		padding: 0;
	}
	.odd.maly span,
	.odd.maly em {
		display: none;
	}
	.odd.mezera {
		border-style: dashed;
		background: none;
	}
	.legenda {
		display: flex;
		flex-wrap: wrap;
		gap: 4px 20px;
		margin: 0;
		padding: 0;
		list-style: none;
		font-size: var(--fs-sm);
		color: var(--text-dim);
	}
	.legenda b {
		color: var(--text);
		font-weight: 500;
	}
	.legenda span {
		color: var(--text-faint);
		font-size: var(--fs-xs);
	}

	.grafy {
		margin-top: 10px;
	}

	/* Po dnech */
	.hlava {
		display: flex;
		justify-content: space-between;
		gap: 12px;
		flex-wrap: wrap;
	}
	.cteni {
		display: flex;
		gap: 14px;
		font-size: var(--fs-xs);
		color: var(--text-dim);
	}
	.cteni .r {
		color: var(--net-down);
	}
	.cteni .w {
		color: var(--net-up);
	}
	.dny {
		display: flex;
		height: 120px;
		margin-top: 12px;
	}
	.den {
		flex: 1;
		display: flex;
		flex-direction: column;
		padding: 0 2px;
		border-radius: 2px;
	}
	.den.najety {
		background: var(--surface-hover);
	}
	.nahoru,
	.dolu {
		flex: 1;
		display: flex;
		min-height: 0;
	}
	.nahoru {
		align-items: flex-end;
		border-bottom: 1px solid var(--border-strong);
	}
	.den i {
		width: 100%;
	}
	.den i.r {
		background: var(--net-down);
		border-radius: 2px 2px 0 0;
	}
	.den i.w {
		background: var(--net-up);
		border-radius: 0 0 2px 2px;
	}
	.dny-osa {
		display: flex;
		justify-content: space-between;
		margin-top: 5px;
		font-size: var(--fs-3xs);
		color: var(--text-faint);
	}

	/* SMART */
	.tab-obal {
		margin-top: 8px;
		overflow-x: auto;
	}
	table {
		width: 100%;
		border-collapse: collapse;
		font-size: var(--fs-md);
	}
	th {
		font-family: var(--font-mono);
		font-size: var(--fs-2xs);
		font-weight: 400;
		text-transform: uppercase;
		letter-spacing: 0.06em;
		color: var(--text-faint);
		text-align: right;
		padding: 5px 10px;
		border-bottom: 1px solid var(--border);
	}
	td {
		text-align: right;
		padding: 5px 10px;
		border-bottom: 1px dashed var(--border);
		color: var(--text-dim);
		white-space: nowrap;
	}
	tr:hover td {
		background: var(--surface-hover);
	}
	th.l,
	td.l {
		text-align: left;
		width: 99%;
	}
	td.l {
		color: var(--text);
		min-width: 170px;
		max-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	td.l :global(svg) {
		vertical-align: -2px;
	}
	.vysvetli {
		margin-left: 8px;
		font-size: var(--fs-xs);
		color: var(--text-faint);
	}
	td.id {
		color: var(--text-faint);
	}
	td.raw {
		color: var(--text);
	}
	tr.warn td.l,
	tr.warn td.raw {
		color: var(--warn);
	}
	tr.bad td.l,
	tr.bad td.raw {
		color: var(--danger);
	}
	.note {
		margin: 8px 0 0;
		font-size: var(--fs-xs);
		color: var(--text-faint);
	}

	/* O disku */
	dl {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
		gap: 10px 24px;
		margin: 10px 0 0;
	}
	dt {
		font-size: var(--fs-xs);
		color: var(--text-faint);
	}
	dd {
		margin: 0;
		font-size: var(--fs-lg);
	}
	dd button {
		background: none;
		border: none;
		padding: 0 4px;
		color: var(--text-faint);
		cursor: pointer;
		vertical-align: -2px;
	}
	dd button:hover {
		color: var(--text);
	}
	.warn {
		color: var(--warn);
	}
</style>
