<script>
	// Network → Mapa: odkud a kam teď tečou data.
	//
	// Vrstvy: svět (SVG, mění se jen posunem a lupou), čáry a místa (SVG,
	// jednou za 2 s), tečky na čarách (canvas, 30 snímků/s a jen když
	// něco teče). Překreslovat celé SVG kvůli tečkám by zbytečně topilo.
	//
	// Poloha je odhad: zem z přibalené tabulky, město jen u sítí, které
	// ho mají v jménu serveru. Žádná adresa kvůli mapě neopouští počítač.
	import { onMount, untrack } from 'svelte';
	import { SvelteMap } from 'svelte/reactivity';
	import { invoke } from '@tauri-apps/api/core';
	import { Monitor, X, Maximize } from 'lucide-svelte';
	import AppIcon from '$lib/AppIcon.svelte';
	import { fmtObjem } from '$lib/barvy.js';
	import {
		SIRKA,
		VYSKA,
		promitni,
		letisteZeJmena,
		anycast,
		naInternetu,
		polohaPocitace,
		vrchol,
		naOblouku,
		tecek
	} from '$lib/mapa.js';

	let { rows, ikony = {}, bezIkony = {}, onaplikace = () => {} } = $props();

	let data = $state.raw(null);
	let zive = $state.raw({ sekund: 1, radky: [] });
	let chyba = $state('');
	// Adresa → kód země (null = v tabulce není).
	const zeme = new SvelteMap();

	let sirka = $state(0);
	let vyska = $state(0);
	// Lupa a posun; 1 = celý svět na šířku nebo výšku okna.
	let lupa = $state(1);
	let posun = $state([0, 0]);
	let vybrane = $state(null);
	let nad = $state(null);

	const zaklad = $derived(Math.min(sirka / SIRKA, vyska / VYSKA) || 1);
	const k = $derived(zaklad * lupa);
	const kraj = $derived([
		(sirka - SIRKA * k) / 2 + posun[0],
		(vyska - VYSKA * k) / 2 + posun[1]
	]);
	const naObraz = ([x, y]) => [x * k + kraj[0], y * k + kraj[1]];

	const jmenaZemi = new Intl.DisplayNames(['cs'], { type: 'region' });
	const jmenoZeme = (cc) => {
		try {
			return jmenaZemi.of(cc);
		} catch {
			return cc;
		}
	};
	const CESKY = {
		Prague: 'Praha', Vienna: 'Vídeň', Warsaw: 'Varšava', Munich: 'Mnichov', Paris: 'Paříž',
		London: 'Londýn', Milan: 'Milán', Rome: 'Řím', Zurich: 'Curych', Copenhagen: 'Kodaň',
		Brussels: 'Brusel', Budapest: 'Budapešť', Bucharest: 'Bukurešť', Lisbon: 'Lisabon',
		Athens: 'Atény', Moscow: 'Moskva', Singapore: 'Singapur', Tokyo: 'Tokio',
		'Frankfurt am Main': 'Frankfurt', Geneva: 'Ženeva', Krakow: 'Krakov', Kraków: 'Krakov'
	};

	async function nacti() {
		if (document.hidden) return;
		try {
			const [sekund, radky] = await invoke('query_net_zive');
			zive = { sekund: Math.max(1, sekund), radky };
			chyba = '';
		} catch (e) {
			chyba = String(e);
		}
	}
	onMount(() => {
		import('$lib/mapa-data.json').then((m) => (data = m.default));
		nacti();
		const t = setInterval(nacti, 2000);
		return () => clearInterval(t);
	});

	// Všechny dvojice aplikace–server: živý provoz a k němu otevřená
	// spojení, která zrovna mlčí.
	const spoje = $derived.by(() => {
		const m = new Map();
		const aplikace = new Map(rows.map((r) => [r.identity_key, r]));
		const pridej = (r, adresa, jmeno) => {
			const id = r.identity_key + '|' + adresa;
			let s = m.get(id);
			if (!s) m.set(id, (s = { app: r, adresa, jmeno: null, rx: 0, tx: 0 }));
			s.jmeno ??= jmeno ?? null;
			return s;
		};
		for (const [key, c] of zive.radky) {
			const r = aplikace.get(key);
			if (!r || !naInternetu(c.adresa)) continue;
			const s = pridej(r, c.adresa, c.jmeno);
			s.rx += c.rx / zive.sekund;
			s.tx += c.tx / zive.sekund;
		}
		for (const r of rows)
			for (const c of r.conns)
				if (c.state === 'established' && naInternetu(c.remote))
					pridej(r, c.remote, c.remote_name);
		return [...m.values()];
	});

	// Země nových adres; už zjištěné se znovu neptá.
	$effect(() => {
		const nove = [...new Set(spoje.map((s) => s.adresa))].filter((a) => !untrack(() => zeme.has(a)));
		if (!nove.length) return;
		invoke('geo_zeme', { adresy: nove })
			.then((r) => nove.forEach((a, i) => zeme.set(a, r[i] ?? null)))
			.catch((e) => (chyba = String(e)));
	});

	function misto(s) {
		const letiste = data.letiste[letisteZeJmena(s.jmeno)];
		if (letiste) {
			const [lon, lat, mesto, cc] = letiste;
			return {
				id: `${cc}/${mesto}`,
				cc,
				jmeno: CESKY[mesto] ?? mesto,
				pozn: jmenoZeme(cc),
				bod: promitni(lon, lat)
			};
		}
		if (anycast(s.adresa))
			return { id: 'blizko', cc: null, jmeno: 'Nejbližší pobočka', pozn: 'sítě, které odpovídají z mnoha měst naráz', bod: null };
		const cc = zeme.get(s.adresa);
		const stred = cc && data.stredy[cc];
		if (!stred) return null;
		return { id: cc, cc, jmeno: jmenoZeme(cc), pozn: 'město neznáme, bod je uprostřed země', bod: promitni(...stred) };
	}

	const mista = $derived.by(() => {
		if (!data) return { body: [], neznamych: 0 };
		const m = new Map();
		const nezname = new Set();
		for (const s of spoje) {
			const kde = misto(s);
			if (!kde) {
				if (zeme.has(s.adresa)) nezname.add(s.adresa);
				continue;
			}
			let b = m.get(kde.id);
			if (!b) m.set(kde.id, (b = { ...kde, rx: 0, tx: 0, aplikace: new Map() }));
			b.rx += s.rx;
			b.tx += s.tx;
			let a = b.aplikace.get(s.app.identity_key);
			if (!a) b.aplikace.set(s.app.identity_key, (a = { app: s.app, rx: 0, tx: 0, servery: [] }));
			a.rx += s.rx;
			a.tx += s.tx;
			a.servery.push(s.jmeno ?? s.adresa);
		}
		return {
			body: [...m.values()].sort((a, b) => b.rx + b.tx - a.rx - a.tx),
			neznamych: nezname.size
		};
	});
	const sousedi = $derived(new Set(mista.body.map((b) => b.cc)));
	const pc = $derived(data ? promitni(...polohaPocitace(data.zony)) : [SIRKA / 2, VYSKA / 2]);

	// Server ve stejném městě by ležel pod ikonou počítače. Odsune se
	// kousek stranou, aby byla čára vidět.
	const ODSTUP = 34;
	const uzly = $derived.by(() => {
		const a = naObraz(pc);
		const popisky = [];
		return mista.body.map((b) => {
			let p = b.bod ? naObraz(b.bod) : [a[0] + ODSTUP * 1.5, a[1] - ODSTUP * 1.1];
			const dx = p[0] - a[0];
			const dy = p[1] - a[1];
			const d = Math.hypot(dx, dy);
			if (d < ODSTUP) {
				const [ux, uy] = d > 3 ? [dx / d, dy / d] : [-0.8, 0.6];
				p = [a[0] + ux * ODSTUP, a[1] + uy * ODSTUP];
			}
			const c = vrchol(a, p);
			const tece = b.rx + b.tx >= 1;
			// Popisek jen tam, kde nepřekryje jiný; větší provoz má přednost.
			const w = b.jmeno.length * 6.6 + 8;
			const r = [p[0] + 8, p[1] - 8, p[0] + 8 + w, p[1] + 8];
			const volno =
				!(r[0] < a[0] + 14 && r[2] > a[0] - 14 && r[1] < a[1] + 12 && r[3] > a[1] - 12) &&
				popisky.every((o) => r[2] < o[0] || r[0] > o[2] || r[3] < o[1] || r[1] > o[3]);
			if (volno) popisky.push(r);
			return { ...b, p, c, tece, volno, r: 3 + Math.min(5, Math.log10(1 + b.rx + b.tx) * 0.8) };
		});
	});
	const detail = $derived(mista.body.find((b) => b.id === vybrane) ?? null);

	// ── tečky ──
	let platno = $state();
	let barvy = { rx: '#7cc0ff', tx: '#c4a7ff' };
	const klidne = matchMedia('(prefers-reduced-motion: reduce)');
	// Kolik cesty tečky urazily. Drží se mimo $state: mění se 30× za vteřinu.
	let draha = 0;

	function kresli() {
		const dpr = window.devicePixelRatio || 1;
		const ctx = platno.getContext('2d');
		ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
		ctx.clearRect(0, 0, sirka, vyska);
		const a = naObraz(pc);
		for (const u of uzly) {
			// Stahování jede k počítači, odesílání od něj, každé při své
			// straně čáry, ať se tečky nepotkávají na jedné dráze.
			for (const [smer, bps] of [['rx', u.rx], ['tx', u.tx]]) {
				const n = tecek(bps);
				if (!n) continue;
				const delka = Math.max(40, Math.hypot(u.p[0] - a[0], u.p[1] - a[1]) * 1.15);
				ctx.fillStyle = barvy[smer];
				ctx.globalAlpha = vybrane && vybrane !== u.id ? 0.25 : 1;
				for (let i = 0; i < n; i++) {
					const t0 = (draha / delka + i / n) % 1;
					const t = smer === 'rx' ? 1 - t0 : t0;
					const [x, y] = naOblouku(a, u.c, u.p, t);
					const [x2, y2] = naOblouku(a, u.c, u.p, Math.min(1, t + 0.01));
					const d = Math.hypot(x2 - x, y2 - y) || 1;
					const s = smer === 'rx' ? 2.4 : -2.4;
					ctx.beginPath();
					ctx.arc(x - ((y2 - y) / d) * s, y + ((x2 - x) / d) * s, 2.1, 0, 7);
					ctx.fill();
				}
			}
		}
		ctx.globalAlpha = 1;
	}

	const jede = $derived(uzly.some((u) => u.tece));
	$effect(() => {
		if (!platno || !sirka || !vyska) return;
		const dpr = window.devicePixelRatio || 1;
		platno.width = Math.round(sirka * dpr);
		platno.height = Math.round(vyska * dpr);
		untrack(kresli);
	});
	// Po změně dat nebo lupy se kreslí hned, i když se zrovna nic nehýbe.
	$effect(() => {
		uzly;
		vybrane;
		if (platno && sirka) untrack(kresli);
	});
	$effect(() => {
		if (!jede || !platno || klidne.matches) return;
		let id;
		let pred = performance.now();
		const krok = (t) => {
			id = requestAnimationFrame(krok);
			if (t - pred < 31) return;
			// Po návratu ze skrytého okna se nedohání, co uteklo.
			draha += Math.min(100, t - pred) * 0.075;
			pred = t;
			kresli();
		};
		id = requestAnimationFrame(krok);
		return () => cancelAnimationFrame(id);
	});
	onMount(() => {
		const s = getComputedStyle(platno);
		barvy = {
			rx: s.getPropertyValue('--net-down').trim() || barvy.rx,
			tx: s.getPropertyValue('--net-up').trim() || barvy.tx
		};
	});

	// ── lupa a posun ──
	let obal = $state();
	function nastav(novaLupa, [x, y]) {
		const l = Math.min(14, Math.max(1, novaLupa));
		const pom = l / lupa;
		// Bod pod myší zůstane na místě.
		const sx = sirka / 2 + posun[0];
		const sy = vyska / 2 + posun[1];
		omez(l, [x - (x - sx) * pom - sirka / 2, y - (y - sy) * pom - vyska / 2]);
	}
	function omez(l, [px, py]) {
		lupa = l;
		const mx = Math.max(0, (SIRKA * zaklad * l - sirka) / 2) + (l > 1 ? 60 : 0);
		const my = Math.max(0, (VYSKA * zaklad * l - vyska) / 2) + (l > 1 ? 60 : 0);
		posun = [Math.min(mx, Math.max(-mx, px)), Math.min(my, Math.max(-my, py))];
	}
	$effect(() => {
		if (!obal) return;
		// Svelte věší wheel pasivně, posun stránky by pak nešel zastavit.
		const kolo = (e) => {
			e.preventDefault();
			const o = obal.getBoundingClientRect();
			nastav(lupa * Math.exp(-e.deltaY * 0.0016), [e.clientX - o.left, e.clientY - o.top]);
		};
		obal.addEventListener('wheel', kolo, { passive: false });
		return () => obal?.removeEventListener('wheel', kolo);
	});
	let tah = null;
	function chyt(e) {
		if (e.button !== 0) return;
		tah = { x: e.clientX, y: e.clientY, od: posun, hnul: false };
	}
	function tahni(e) {
		if (!tah) return;
		const dx = e.clientX - tah.x;
		const dy = e.clientY - tah.y;
		if (Math.abs(dx) + Math.abs(dy) > 4) tah.hnul = true;
		if (tah.hnul) omez(lupa, [tah.od[0] + dx, tah.od[1] + dy]);
	}
	let potazeno = false;
	function pust() {
		potazeno = !!tah?.hnul;
		tah = null;
	}
	function klik(id) {
		// Konec tažení je taky klik; ten výběr měnit nemá.
		if (potazeno) return;
		vybrane = id === vybrane ? null : id;
	}
	const rychlost = (b) => (b >= 1 ? fmtObjem(b) + '/s' : '—');
</script>

<svelte:window onpointermove={tahni} onpointerup={pust} />

<div class="mapa" bind:this={obal} bind:clientWidth={sirka} bind:clientHeight={vyska}>
	<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
	<svg class="svet" onpointerdown={chyt} onclick={() => klik(null)}>
		{#if data}
			<g transform="translate({kraj[0]} {kraj[1]}) scale({k})">
				{#each data.obrysy as [cc, d], i (i)}
					<path {d} class:soused={cc && sousedi.has(cc)} />
				{/each}
			</g>
		{/if}
	</svg>

	<svg class="cary">
		{#if data}
			{@const a = naObraz(pc)}
			{#each uzly as u (u.id)}
				<path
					class="cara"
					class:tece={u.tece}
					class:ztlum={vybrane && vybrane !== u.id}
					d="M{a[0]} {a[1]}Q{u.c[0]} {u.c[1]} {u.p[0]} {u.p[1]}"
				/>
			{/each}
		{/if}
	</svg>
	<canvas bind:this={platno}></canvas>

	<svg class="body">
		{#each uzly as u (u.id)}
			<g
				class="uzel"
				class:vybrany={vybrane === u.id}
				class:ztlum={vybrane && vybrane !== u.id}
				transform="translate({u.p[0]} {u.p[1]})"
				role="button"
				tabindex="0"
				aria-label={u.jmeno}
				onclick={() => klik(u.id)}
				onkeydown={(e) => (e.key === 'Enter' || e.key === ' ') && (vybrane = u.id)}
				onpointerenter={() => (nad = u.id)}
				onpointerleave={() => (nad = null)}
			>
				<circle r="13" class="chytit" />
				<circle r={u.r} class="tecka" class:tece={u.tece} class:blizko={!u.bod} />
				{#if u.volno || nad === u.id || vybrane === u.id}
					<text x="10" y="4">{u.jmeno}</text>
				{/if}
			</g>
		{/each}
	</svg>

	{#if data && sirka}
		{@const a = naObraz(pc)}
		<span class="pc" style:left="{a[0]}px" style:top="{a[1]}px" title="Tenhle počítač (místo podle časového pásma Windows)">
			<Monitor size={15} />
		</span>
	{/if}

	<div class="legenda label-tech">
		<span><i class="rx"></i> staženo</span>
		<span><i class="tx"></i> odesláno</span>
		<span title="Zem se hledá v tabulce přibalené v aplikaci, adresy se nikam neposílají. Město je známé jen u sítí, které ho mají v jménu serveru.">
			poloha je odhad
		</span>
		{#if mista.neznamych}<span>{mista.neznamych}× poloha neznámá</span>{/if}
		{#if chyba}<span class="chyba">{chyba}</span>
		{:else if data && !uzly.length}<span>teď žádné spojení do internetu</span>{/if}
	</div>

	{#if lupa > 1}
		<button class="cely" onclick={() => omez(1, [0, 0])}><Maximize size={13} /> Celý svět</button>
	{/if}

	{#if detail}
		<aside>
			<header>
				<div>
					<h2>{detail.jmeno}</h2>
					<p>{detail.pozn}</p>
				</div>
				<button class="zavri" aria-label="Zavřít" onclick={() => (vybrane = null)}><X size={15} /></button>
			</header>
			<p class="value-mono souhrn">
				<span class="down">↓ {rychlost(detail.rx)}</span>
				<span class="up">↑ {rychlost(detail.tx)}</span>
			</p>
			<ul>
				{#each [...detail.aplikace.values()].sort((x, y) => y.rx + y.tx - x.rx - x.tx) as p (p.app.identity_key)}
					<li>
						<button title="Ukázat v seznamu" onclick={() => onaplikace(p.app.identity_key)}>
							<AppIcon
								src={ikony[p.app.identity_key]}
								name={p.app.app_name}
								size={18}
								klic={p.app.identity_key}
								pid={p.app.conns?.[0]?.pid ?? 0}
								zaloha={!!bezIkony[p.app.identity_key]}
							/>
							<span class="jm">{p.app.app_name}</span>
							{#if p.rx >= 1}<span class="value-mono down">↓ {rychlost(p.rx)}</span>{/if}
							{#if p.tx >= 1}<span class="value-mono up">↑ {rychlost(p.tx)}</span>{/if}
						</button>
						<p class="servery value-mono">
							{#each p.servery.slice(0, 5) as s (s)}<span>{s}</span>{/each}
							{#if p.servery.length > 5}<span>a další {p.servery.length - 5}</span>{/if}
						</p>
					</li>
				{/each}
			</ul>
		</aside>
	{/if}
</div>

<style>
	.mapa {
		position: relative;
		flex: 1;
		min-height: 0;
		overflow: hidden;
		border: 1px dashed var(--border);
		border-radius: var(--radius);
		background: var(--surface);
		user-select: none;
	}
	svg,
	canvas {
		position: absolute;
		inset: 0;
		width: 100%;
		height: 100%;
	}
	.svet {
		cursor: grab;
	}
	.svet:active {
		cursor: grabbing;
	}
	.svet path {
		fill: rgba(255, 255, 255, 0.055);
		stroke: rgba(255, 255, 255, 0.13);
		stroke-width: 0.7;
		vector-effect: non-scaling-stroke;
		stroke-linejoin: round;
		transition: fill 300ms ease;
	}
	.svet path.soused {
		fill: rgba(255, 255, 255, 0.13);
	}
	.cary,
	.body,
	canvas {
		pointer-events: none;
	}
	.cara {
		fill: none;
		stroke: #fff;
		stroke-width: 1;
		stroke-dasharray: 4 5;
		opacity: 0.2;
		transition: opacity 180ms ease;
	}
	.cara.tece {
		opacity: 0.55;
	}
	.cara.ztlum {
		opacity: 0.08;
	}
	.uzel {
		pointer-events: auto;
		cursor: pointer;
		outline: none;
		transition: opacity 180ms ease;
	}
	.uzel.ztlum {
		opacity: 0.35;
	}
	.chytit {
		fill: transparent;
	}
	.tecka {
		fill: rgba(255, 255, 255, 0.45);
		transition: r 300ms ease;
	}
	.tecka.tece {
		fill: #fff;
	}
	/* Bez skutečné polohy: jen kroužek vedle počítače, ne bod na mapě. */
	.tecka.blizko {
		fill: #1b1c22;
		stroke: #fff;
		stroke-width: 1.5;
		stroke-dasharray: 2.5 2;
	}
	.uzel:hover .tecka,
	.uzel:focus-visible .tecka,
	.uzel.vybrany .tecka {
		stroke: rgba(255, 255, 255, 0.35);
		stroke-width: 5;
	}
	.uzel text {
		fill: var(--text);
		font-size: 11.5px;
		paint-order: stroke;
		stroke: rgba(15, 16, 20, 0.85);
		stroke-width: 3px;
	}
	.pc {
		position: absolute;
		display: grid;
		place-items: center;
		width: 26px;
		height: 26px;
		margin: -13px 0 0 -13px;
		border-radius: 50%;
		background: #1b1c22;
		border: 1px solid rgba(255, 255, 255, 0.55);
		color: #fff;
	}
	.legenda {
		position: absolute;
		left: 12px;
		bottom: 10px;
		display: flex;
		gap: 14px;
		padding: 4px 9px;
		border-radius: var(--radius-sm);
		background: rgba(20, 21, 26, 0.8);
		color: var(--text-dim);
	}
	.legenda i {
		display: inline-block;
		width: 7px;
		height: 7px;
		margin-right: 3px;
		border-radius: 50%;
	}
	.legenda .rx {
		background: var(--net-down);
	}
	.legenda .tx {
		background: var(--net-up);
	}
	.chyba {
		color: var(--warn);
	}
	.cely {
		position: absolute;
		left: 12px;
		top: 12px;
		display: inline-flex;
		align-items: center;
		gap: 6px;
		padding: 5px 10px;
		border: 1px solid var(--border-strong);
		border-radius: var(--radius-sm);
		background: #1b1c22;
		color: var(--text-dim);
		font: inherit;
		font-size: var(--fs-sm);
		cursor: pointer;
	}
	.cely:hover {
		color: var(--text);
	}
	aside {
		position: absolute;
		top: 12px;
		right: 12px;
		width: 300px;
		max-height: calc(100% - 24px);
		overflow-y: auto;
		padding: 12px;
		border: 1px solid var(--border-strong);
		border-radius: var(--radius);
		background: #1b1c22;
		user-select: text;
	}
	aside header {
		display: flex;
		justify-content: space-between;
		gap: 10px;
	}
	aside h2 {
		margin: 0;
		font-size: 1rem;
		font-weight: 600;
	}
	aside header p {
		margin: 2px 0 0;
		font-size: var(--fs-sm);
		color: var(--text-dim);
	}
	.zavri {
		align-self: flex-start;
		padding: 3px;
		border: 0;
		background: none;
		color: var(--text-dim);
		cursor: pointer;
	}
	.zavri:hover {
		color: var(--text);
	}
	.souhrn {
		display: flex;
		gap: 12px;
		margin: 8px 0;
	}
	.down {
		color: var(--net-down);
	}
	.up {
		color: var(--net-up);
	}
	aside ul {
		list-style: none;
		margin: 0;
		padding: 0;
	}
	aside li {
		padding: 6px 0;
		border-top: 1px solid var(--border);
	}
	aside li button {
		display: flex;
		align-items: center;
		gap: 8px;
		width: 100%;
		padding: 2px;
		border: 0;
		border-radius: var(--radius-sm);
		background: none;
		color: var(--text);
		font: inherit;
		font-size: var(--fs-sm);
		text-align: left;
		cursor: pointer;
	}
	aside li button:hover {
		background: var(--surface-hover);
	}
	.jm {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.servery {
		display: flex;
		flex-direction: column;
		margin: 2px 0 0 28px;
		font-size: var(--fs-xs);
		color: var(--text-dim);
		word-break: break-all;
	}
</style>
