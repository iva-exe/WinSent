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
	import { rozbal } from '$lib/rozbal.js';
	import { SvelteMap } from 'svelte/reactivity';
	import { invoke } from '@tauri-apps/api/core';
	import { Monitor, X, Maximize, CloudOff } from 'lucide-svelte';
	import AppIcon from '$lib/AppIcon.svelte';
	import { fmtObjem } from '$lib/barvy.js';
	import { prefs, setPref } from '$lib/prefs.svelte.js';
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
	// Kdo s kým mluvil za posledních 24 h: [klíč, protějšek, naposledy].
	let nedavne = $state.raw([]);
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
	async function nactiNedavne() {
		if (document.hidden || !prefs.sitNedavne) return;
		try {
			nedavne = await invoke('query_net_mista', { from: Math.floor(Date.now() / 1000) - 86400 });
		} catch (e) {
			chyba = String(e);
		}
	}
	$effect(() => {
		if (prefs.sitNedavne) untrack(nactiNedavne);
		else nedavne = [];
	});
	onMount(() => {
		import('$lib/mapa-data.json').then((m) => (data = m.default));
		nacti();
		const t = setInterval(nacti, 2000);
		const t2 = setInterval(nactiNedavne, 30000);
		return () => {
			clearInterval(t);
			clearInterval(t2);
		};
	});

	// Všechny dvojice aplikace–server: živý provoz, otevřená spojení,
	// která zrovna mlčí, a na přání i nedávné (`drive` = teď už nic).
	const spoje = $derived.by(() => {
		const m = new Map();
		const aplikace = new Map(rows.map((r) => [r.identity_key, r]));
		const pridej = (r, adresa, jmeno) => {
			const id = r.identity_key + '|' + adresa;
			let s = m.get(id);
			if (!s) m.set(id, (s = { app: r, adresa, jmeno: null, rx: 0, tx: 0, drive: null }));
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
		for (const [key, c, ts] of nedavne) {
			const r = aplikace.get(key);
			if (!r || !naInternetu(c.adresa) || m.has(key + '|' + c.adresa)) continue;
			pridej(r, c.adresa, c.jmeno).drive = { ts, rx: c.rx, tx: c.tx };
		}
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
		const sit = anycast(s.adresa);
		if (sit)
			return {
				id: 'anycast',
				jmeno: sit,
				pozn: 'Tyhle sítě mají jednu IP adresu na stovkách serverů po celém světě naráz a ozve se ten nejblíž k tobě. Který to byl, z adresy poznat nejde, takže na mapě není kam je dát.',
				bod: null,
				sit
			};
		if (!zeme.has(s.adresa)) return null;
		const cc = zeme.get(s.adresa);
		const stred = cc && data.stredy[cc];
		if (!stred)
			return { id: 'nezname', jmeno: 'Neznámá poloha', pozn: 'Tyhle adresy v tabulce zemí nejsou.', bod: null };
		return { id: cc, cc, jmeno: jmenoZeme(cc), pozn: 'město neznáme, bod je uprostřed země', bod: promitni(...stred) };
	}

	const mista = $derived.by(() => {
		if (!data) return [];
		const m = new Map();
		for (const s of spoje) {
			const kde = misto(s);
			if (!kde) continue;
			let b = m.get(kde.id);
			if (!b) m.set(kde.id, (b = { ...kde, rx: 0, tx: 0, zive: false, spoje: [] }));
			b.rx += s.rx;
			b.tx += s.tx;
			b.zive ||= !s.drive;
			b.spoje.push(kde.sit ? { ...s, sit: kde.sit } : s);
		}
		// Jména těch sítí řeknou víc než jakýkoli společný název.
		const a = m.get('anycast');
		if (a) {
			const site = [...new Set(a.spoje.map((s) => s.sit))].sort();
			a.jmeno = new Intl.ListFormat('cs').format(site);
		}
		return [...m.values()].sort((a, b) => b.zive - a.zive || b.rx + b.tx - a.rx - a.tx);
	});
	const sousedi = $derived(new Set(mista.filter((b) => b.zive).map((b) => b.cc)));
	// Co na mapě místo nemá, má vlastní tlačítko mimo ni.
	const bezMista = $derived(mista.filter((b) => !b.bod));
	const pc = $derived(data ? promitni(...polohaPocitace(data.zony)) : [SIRKA / 2, VYSKA / 2]);

	// Místo, které při téhle lupě leží pod ikonou počítače, patří k ní:
	// body se nikam neodsouvají, každý je přesně tam, kde je.
	const POD_IKONOU = 17;
	const naMape = $derived.by(() => {
		const a = naObraz(pc);
		const u = { tady: [], jinde: [] };
		for (const b of mista) {
			if (!b.bod) continue;
			const p = naObraz(b.bod);
			const blizko = Math.hypot(p[0] - a[0], p[1] - a[1]) < POD_IKONOU;
			(blizko ? u.tady : u.jinde).push({ ...b, p });
		}
		return u;
	});
	// Všechna místa pod ikonou počítače dohromady.
	const tady = $derived.by(() => {
		const t = naMape.tady;
		if (!t.length) return null;
		const jmena = t.map((b) => b.jmeno);
		return {
			id: 'tady',
			jmeno: jmena.length > 2 ? `${jmena[0]} a ${jmena.length - 1} další` : jmena.join(' a '),
			pozn: t.length > 1 ? `${jmena.join(', ')}. Po přiblížení se místa rozdělí.` : (t[0].pozn ?? ''),
			rx: t.reduce((s, b) => s + b.rx, 0),
			tx: t.reduce((s, b) => s + b.tx, 0),
			zive: t.some((b) => b.zive),
			spoje: t.flatMap((b) => b.spoje)
		};
	});
	const uzly = $derived.by(() => {
		const a = naObraz(pc);
		const popisky = tady ? [[a[0] + 14, a[1] - 8, a[0] + 22 + tady.jmeno.length * 6.6, a[1] + 8]] : [];
		return naMape.jinde.map((b) => {
			const p = b.p;
			const c = vrchol(a, p);
			const tece = b.rx + b.tx >= 1;
			// Popisek vpravo, když tam něco je, tak vlevo, jinak žádný. Větší
			// provoz má přednost.
			const w = b.jmeno.length * 6.6 + 8;
			const r = [
				[p[0] + 8, p[1] - 8, p[0] + 8 + w, p[1] + 8],
				[p[0] - 8 - w, p[1] - 8, p[0] - 8, p[1] + 8]
			].find(
				(r) =>
					!(r[0] < a[0] + 14 && r[2] > a[0] - 14 && r[1] < a[1] + 12 && r[3] > a[1] - 12) &&
					popisky.every((o) => r[2] < o[0] || r[0] > o[2] || r[3] < o[1] || r[1] > o[3])
			);
			if (r) popisky.push(r);
			return { ...b, c, tece, volno: !!r, vlevo: !!r && r[0] < p[0], r: 3 + Math.min(5, Math.log10(1 + b.rx + b.tx) * 0.8) };
		});
	});
	// Aplikace v panelu, u které jsou vidět všechny servery, ne jen pár.
	let rozbalene = $state(null);
	$effect(() => {
		vybrane;
		rozbalene = null;
	});
	const detail = $derived.by(() => {
		const b = vybrane === 'tady' ? tady : mista.find((x) => x.id === vybrane);
		if (!b) return null;
		const m = new Map();
		for (const s of b.spoje) {
			let a = m.get(s.app.identity_key);
			if (!a)
				m.set(s.app.identity_key, (a = { app: s.app, rx: 0, tx: 0, zive: false, drive: 0, objem: 0, servery: [] }));
			a.rx += s.rx;
			a.tx += s.tx;
			a.zive ||= !s.drive;
			if (s.drive) {
				a.drive = Math.max(a.drive, s.drive.ts);
				a.objem += s.drive.rx + s.drive.tx;
			}
			a.servery.push({
				id: s.adresa,
				text: (s.jmeno ?? s.adresa) + (s.sit ? ` · ${s.sit}` : ''),
				drive: !!s.drive
			});
		}
		for (const a of m.values()) a.servery.sort((x, y) => x.drive - y.drive);
		return {
			...b,
			aplikace: [...m.values()].sort(
				(x, y) => y.zive - x.zive || y.rx + y.tx - x.rx - x.tx || y.drive - x.drive
			)
		};
	});
	const cas = (t) => new Date(t * 1000).toLocaleTimeString('cs-CZ', { hour: '2-digit', minute: '2-digit' });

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
	let panel = $state();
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
			// Nad panelem kolečko posouvá jeho seznam, mapa se nehne.
			if (panel?.contains(e.target)) {
				if (panel.scrollHeight <= panel.clientHeight) e.preventDefault();
				return;
			}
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
					class:drive={!u.zive}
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
				class:drive={!u.zive}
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
				<circle r={u.r} class="tecka" class:tece={u.tece} />
				{#if u.volno || nad === u.id || vybrane === u.id}
					<text x={u.vlevo ? -10 : 10} y="4" text-anchor={u.vlevo ? 'end' : 'start'}>{u.jmeno}</text>
				{/if}
			</g>
		{/each}
	</svg>

	{#if data && sirka}
		{@const a = naObraz(pc)}
		<button
			class="pc"
			class:tece={tady && tady.rx + tady.tx >= 1}
			class:vybrany={vybrane === 'tady'}
			disabled={!tady}
			style:left="{a[0]}px"
			style:top="{a[1]}px"
			title={tady
				? `Tenhle počítač a servery hned u něj: ${tady.jmeno}`
				: 'Tenhle počítač (místo podle časového pásma Windows)'}
			onclick={() => klik('tady')}
		>
			<Monitor size={15} />
			{#if tady}<span class="u-pc" class:drive={!tady.zive}>{tady.jmeno}</span>{/if}
		</button>
	{/if}

	<div class="legenda label-tech">
		<span><i class="rx"></i> staženo</span>
		<span><i class="tx"></i> odesláno</span>
		<span title="Zem se hledá v tabulce přibalené v aplikaci, adresy se nikam neposílají. Město je známé jen u sítí, které ho mají v jménu serveru.">
			poloha je odhad
		</span>
		{#if chyba}<span class="chyba">{chyba}</span>
		{:else if data && !mista.length}<span>teď žádné spojení do internetu</span>{/if}
	</div>

	<div class="ovladani">
		<button
			class="prepni"
			role="switch"
			aria-checked={prefs.sitNedavne}
			title="Šedě přidá i místa za posledních 24 hodin, se kterými teď spojení není"
			onclick={() => setPref('sitNedavne', !prefs.sitNedavne)}
		>
			<span class="sw" class:on={prefs.sitNedavne}><span class="knob"></span></span>
			I nedávné (24 h)
		</button>
		{#if lupa > 1}
			<button onclick={() => omez(1, [0, 0])}><Maximize size={13} /> Celý svět</button>
		{/if}
	</div>

	{#if bezMista.length}
		<div class="bez-mista">
			<span class="label-tech">mimo mapu</span>
			{#each bezMista as b (b.id)}
				<button class:vybrany={vybrane === b.id} class:drive={!b.zive} onclick={() => klik(b.id)}>
					<CloudOff size={13} />
					{b.jmeno}
					{#if b.rx >= 1}<span class="value-mono down">↓ {rychlost(b.rx)}</span>{/if}
					{#if b.tx >= 1}<span class="value-mono up">↑ {rychlost(b.tx)}</span>{/if}
				</button>
			{/each}
		</div>
	{/if}

	{#if detail}
		<aside bind:this={panel}>
			<header>
				<div>
					<h2>{detail.jmeno}</h2>
					<p>{detail.pozn}</p>
				</div>
				<button class="zavri" aria-label="Zavřít" onclick={() => (vybrane = null)}><X size={15} /></button>
			</header>
			{#if detail.zive}
				<p class="value-mono souhrn">
					<span class="down">↓ {rychlost(detail.rx)}</span>
					<span class="up">↑ {rychlost(detail.tx)}</span>
				</p>
			{/if}
			<ul>
				{#each detail.aplikace as p (p.app.identity_key)}
					<li class:drive={!p.zive}>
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
							{#if !p.zive}
								<span class="value-mono kdy" title="kdy spolu mluvili naposledy a kolik za 24 hodin přenesli">
									{cas(p.drive)} · {fmtObjem(p.objem)}
								</span>
							{/if}
						</button>
						<p class="servery value-mono">
							{#each p.servery.slice(0, 5) as s (s.id)}<span class:drive={s.drive}>{s.text}</span>{/each}
							{#if rozbalene === p.app.identity_key}
								<span class="zbytek" transition:rozbal>
									{#each p.servery.slice(5) as s (s.id)}<span class:drive={s.drive}>{s.text}</span>{/each}
								</span>
							{/if}
							{#if p.servery.length > 5}
								<button
									class="dalsi"
									onclick={() =>
										(rozbalene = rozbalene === p.app.identity_key ? null : p.app.identity_key)}
								>
									{rozbalene === p.app.identity_key ? 'sbalit' : `ukázat všech ${p.servery.length}`}
								</button>
							{/if}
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
	.cara.drive {
		stroke: #8a8a93;
		opacity: 0.3;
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
	.uzel.drive .tecka {
		fill: #6f6f78;
	}
	.uzel.drive text {
		fill: #a0a0aa;
	}
	.uzel.vybrany text {
		fill: var(--text);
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
		padding: 0;
		color: #fff;
		cursor: pointer;
	}
	.pc:disabled {
		cursor: default;
	}
	/* Servery hned u počítače čáru nemají, provoz s nimi ukáže kruh. */
	.pc.tece::after {
		content: '';
		position: absolute;
		inset: -1px;
		border: 1px solid var(--net-down);
		border-radius: 50%;
		animation: kruh 1.8s ease-out infinite;
		pointer-events: none;
	}
	.pc.vybrany,
	.pc:not(:disabled):hover {
		box-shadow: 0 0 0 3px rgba(255, 255, 255, 0.2);
	}
	@keyframes kruh {
		from {
			opacity: 0.9;
		}
		to {
			transform: scale(1.8);
			opacity: 0;
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.pc.tece::after {
			animation: none;
		}
	}
	.u-pc {
		position: absolute;
		left: 30px;
		font-size: 11.5px;
		white-space: nowrap;
		text-shadow:
			0 0 3px #0f1014,
			0 0 3px #0f1014;
	}
	.u-pc.drive {
		color: #a0a0aa;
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
	.ovladani {
		position: absolute;
		left: 12px;
		top: 12px;
		display: flex;
		gap: 8px;
	}
	.bez-mista {
		position: absolute;
		right: 12px;
		bottom: 10px;
		display: flex;
		align-items: center;
		gap: 8px;
	}
	.ovladani button,
	.bez-mista button {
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
	.ovladani button:hover,
	.bez-mista button:hover,
	.bez-mista button.vybrany,
	.prepni[aria-checked='true'] {
		color: var(--text);
	}
	.bez-mista button.vybrany {
		border-color: rgba(255, 255, 255, 0.4);
	}
	.bez-mista button.drive {
		color: var(--text-faint);
	}
	.sw {
		position: relative;
		width: 28px;
		height: 16px;
		border: 1px solid var(--border-strong);
		border-radius: 999px;
		background: var(--surface-hover);
	}
	.knob {
		position: absolute;
		top: 2px;
		left: 2px;
		width: 10px;
		height: 10px;
		border-radius: 50%;
		background: var(--text-faint);
		transition:
			transform 200ms cubic-bezier(0.3, 0.8, 0.25, 1),
			background 200ms ease;
	}
	.sw.on .knob {
		transform: translateX(12px);
		background: var(--text);
	}
	aside {
		position: absolute;
		top: 12px;
		right: 12px;
		width: 300px;
		max-height: calc(100% - 64px);
		overflow-y: auto;
		overscroll-behavior: contain;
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
	aside li.drive .jm,
	.kdy {
		color: var(--text-dim);
	}
	.kdy {
		font-size: var(--fs-xs);
	}
	aside li.drive :global(img) {
		filter: grayscale(0.8);
		opacity: 0.6;
	}
	aside .servery .dalsi {
		width: auto;
		padding: 2px 0;
		border: none;
		background: none;
		font: inherit;
		color: var(--text-faint);
		text-align: left;
		text-decoration: underline;
		text-underline-offset: 2px;
		cursor: pointer;
	}
	aside .servery .dalsi:hover {
		background: none;
		color: var(--text);
	}
	.zbytek {
		display: flex;
		flex-direction: column;
	}
	.servery .drive {
		color: #85858e;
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
