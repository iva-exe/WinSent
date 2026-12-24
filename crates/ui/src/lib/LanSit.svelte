<script>
	// Network → Lokální síť: graf zařízení ve stylu Packet Traceru.
	//
	// Uprostřed směrovač, nahoře internet, kolem zařízení. Přepínače
	// a přístupové body mezi nimi počítač nevidí, proto se nekreslí —
	// čára říká „je v téhle síti", ne „vede tudy kabel".
	//
	// Provoz na čarách je jen ten, který jde přes tenhle počítač. Celou
	// domácnost umí říct jedině směrovač, a jen na čáře k internetu.
	import { onMount, untrack } from 'svelte';
	import { invoke } from '@tauri-apps/api/core';
	import { ChevronRight, LoaderCircle, Maximize, Minus, Plus, Radar, RotateCcw, TriangleAlert } from 'lucide-svelte';
	import LanIkona from '$lib/LanIkona.svelte';
	import LanDetail from '$lib/LanDetail.svelte';
	import LanRizika from '$lib/LanRizika.svelte';
	import { hlidka, pamet } from '$lib/lanhlidka.svelte.js';
	import { posuvne } from '$lib/posuvne.js';
	import { rozbal } from '$lib/rozbal.js';
	import { openMenu, akceKopirovat, oddelovac } from '$lib/itemmenu.svelte.js';
	import { fmtObjem } from '$lib/barvy.js';
	import { naInternetu, tecek } from '$lib/mapa.js';
	import { DRUHY, SKUPINY, jmenoZarizeni, okraj, pred, rozdilCitace, rozmisti, skupina, spoj, tesnost } from '$lib/lan.js';

	let { filter = '', ikony, bezIkony, nacti, onaplikace, onmapa } = $props();

	const now = () => Math.floor(Date.now() / 1000);
	let ted = $state(now());
	let prehled = $state.raw(null);
	let chyba = $state('');
	// Síť vybraná uživatelem; null = ta, přes kterou jde internet.
	let chci = $state(null);
	let vybrane = $state(null);
	// Paměť není $state, změny v ní hlásí tohle počítadlo.
	let zmena = $state(0);

	const sit = $derived(prehled?.site.find((s) => s.index === prehled.vybrana) ?? null);
	const klicSite = $derived(
		prehled?.zarizeni.find((z) => z.brana)?.mac ?? (sit ? `${sit.ip}/${sit.predpona}` : '')
	);
	const zarizeni = $derived.by(() => {
		zmena;
		if (!sit) return [];
		return spoj(prehled.zarizeni, pamet.sit(klicSite, ted), ted);
	});

	// Sama se prohledá jen síť, kterou má Windows za soukromou nebo
	// firemní; v kavárně na tlačítko.
	const zkuseno = new Set();
	async function nactiPrehled() {
		if (document.hidden) return;
		try {
			const p = await invoke('lan_prehled', { sit: chci });
			prehled = p;
			ted = now();
			chyba = '';
			const s = p.site.find((x) => x.index === p.vybrana);
			if (!s) return;
			const brana = p.zarizeni.find((z) => z.brana);
			if (brana) {
				pamet.videno(brana.mac, p.zarizeni, ted);
				// Kdo se dívá sem, ten nová zařízení vidí.
				pamet.prohlednuto(brana.mac, ted);
			}
			const id = `${s.index}|${s.ip}|${s.id}`;
			if (!zkuseno.has(id) && !p.hleda) {
				zkuseno.add(id);
				if (s.kategorie >= 1 && !(p.hledano_ts && ted - p.hledano_ts < 900)) hledej(true);
			}
		} catch (e) {
			chyba = String(e);
		}
	}
	async function hledej(sama = false) {
		if (!prehled?.vybrana) return;
		try {
			await invoke('lan_prohledat', { sit: prehled.vybrana, sama });
			await nactiPrehled();
		} catch (e) {
			chyba = String(e);
		}
	}
	const hleda = $derived(!!prehled?.hleda);
	$effect(() => {
		chci;
		const t = setInterval(nactiPrehled, hleda ? 1000 : 4000);
		untrack(nactiPrehled);
		return () => clearInterval(t);
	});

	// ── provoz ──
	let zive = $state.raw({ sekund: 1, radky: [] });
	let doma = $state.raw(null);
	const brana = $derived(zarizeni.find((z) => z.brana));
	const ptatSe = $derived(brana?.smerovac && brana.online ? brana.ip : null);
	$effect(() => {
		const ip = ptatSe;
		doma = null;
		if (!ip) return;
		let minule = null;
		let bezi = false;
		let zije = true;
		const cti = async () => {
			if (document.hidden || bezi) return;
			bezi = true;
			try {
				const r = await invoke('lan_smerovac', { ip, vse: false });
				const t = performance.now() / 1000;
				if (minule && zije) {
					const s = t - minule.t;
					const rx = rozdilCitace(minule.rx, r.prijato, s);
					const tx = rozdilCitace(minule.tx, r.odeslano, s);
					doma = rx == null || tx == null ? null : { rx, tx };
				}
				minule = { t, rx: r.prijato, tx: r.odeslano };
			} catch {
				if (zije) doma = null;
				minule = null;
			}
			bezi = false;
		};
		cti();
		const t = setInterval(cti, 5000);
		return () => {
			zije = false;
			clearInterval(t);
		};
	});
	onMount(() => {
		hlidka.otevreno = true;
		hlidka.nove = 0;
		return () => (hlidka.otevreno = false);
	});
	onMount(() => {
		const cti = async () => {
			if (document.hidden) return;
			try {
				const [sekund, radky] = await invoke('query_net_zive');
				zive = { sekund, radky };
			} catch {
				/* služba mimo — graf ukáže aspoň zařízení */
			}
		};
		cti();
		const t = setInterval(cti, 2000);
		return () => clearInterval(t);
	});

	// Rychlosti podle zařízení; `ven` je internet, `vse` celý počítač.
	const provoz = $derived.by(() => {
		const kdo = new Map();
		for (const z of zarizeni) {
			if (z.ja) continue;
			kdo.set(z.ip, z.id);
			for (const ip of z.dalsi_ip ?? []) kdo.set(ip, z.id);
		}
		const m = new Map([['internet', { rx: 0, tx: 0 }]]);
		const vse = { rx: 0, tx: 0 };
		for (const [, c] of zive.radky) {
			const id = kdo.get(c.adresa) ?? (naInternetu(c.adresa) ? 'internet' : null);
			if (!id) continue;
			if (!m.has(id)) m.set(id, { rx: 0, tx: 0 });
			for (const smer of ['rx', 'tx']) {
				m.get(id)[smer] += c[smer] / zive.sekund;
				vse[smer] += c[smer] / zive.sekund;
			}
		}
		const ja = zarizeni.find((z) => z.ja);
		if (ja) m.set(ja.id, vse);
		return m;
	});
	const NIC = { rx: 0, tx: 0 };

	// ── graf ──
	let sirka = $state(0);
	let vyska = $state(0);
	let tazeny = $state.raw(null);

	// Přiblížení zařízení nezvětšuje, dává jim víc místa: graf se
	// rozmístí na větší plochu a oknem je z ní vidět výřez.
	const NEJBLIZ = 4;
	let priblizeni = $state(1);
	let posun = $state.raw([0, 0]);
	const plochaW = $derived(sirka * priblizeni);
	const plochaH = $derived(vyska * priblizeni);
	const vyrez = $derived([
		Math.min(0, Math.max(sirka - plochaW, posun[0])),
		Math.min(0, Math.max(vyska - plochaH, posun[1]))
	]);
	function pribliz(krat, x = sirka / 2, y = vyska / 2) {
		const nove = Math.min(NEJBLIZ, Math.max(1, priblizeni * krat));
		const pomer = nove / priblizeni;
		// Co je pod kurzorem, zůstane pod ním.
		posun = [x - (x - vyrez[0]) * pomer, y - (y - vyrez[1]) * pomer];
		priblizeni = nove;
	}
	function kolecko(e) {
		e.preventDefault();
		const o = e.currentTarget.getBoundingClientRect();
		pribliz(Math.exp(-e.deltaY * 0.0015), e.clientX - o.left, e.clientY - o.top);
	}
	// Zařízení vybrané v seznamu se přesune do výřezu.
	$effect(() => {
		vybrane;
		untrack(() => {
			const p = mista.get(vybrane);
			if (!p || priblizeni === 1) return;
			const [x, y] = [p[0] + vyrez[0], p[1] + vyrez[1]];
			if (x < 50 || y < 40 || x > sirka - 50 || y > vyska - 80) posun = [sirka / 2 - p[0], vyska / 2 - p[1]];
		});
	});

	const internet = $derived.by(() => {
		zmena;
		return {
			id: 'internet',
			druh: 'internet',
			ip: '',
			jmeno: 'Internet',
			online: !!brana?.online,
			misto: sit ? pamet.sit(klicSite, ted).zarizeni.internet?.misto : undefined
		};
	});
	// Ve velké firemní síti by se uzly do okna nevešly; přednost mají
	// zařízení, která jsou v síti, zbytek je v seznamu vpravo.
	const strop = $derived(Math.max(12, Math.floor((plochaW * plochaH) / 5000)));
	const uzly = $derived.by(() => {
		if (!sit) return [];
		const podle = (z) => (z.brana || z.ja || z.id === vybrane ? 0 : z.online ? 1 : 2);
		const v = zarizeni.length > strop ? zarizeni.toSorted((a, b) => podle(a) - podle(b)).slice(0, strop) : zarizeni;
		return [...(sit.brana ? [internet] : []), ...v];
	});
	// Zařízení chodí s každým načtením v nových objektech. Rozmístění se
	// počítá znovu, jen když se změní něco, na čem opravdu záleží.
	const klicMist = $derived(
		uzly.map((u) => [u.id, u.ip, u.druh, u.brana ? 1 : 0, u.ja ? 1 : 0, u.misto ?? ''].join()).join(';')
	);
	const uroven = $derived(tesnost(uzly.length, plochaW, plochaH));
	const rozmistene = $derived.by(() => {
		klicMist;
		return rozmisti(
			untrack(() => uzly),
			plochaW,
			plochaH,
			uroven
		);
	});
	const mista = $derived(tazeny ? new Map(rozmistene).set(tazeny.id, tazeny.p) : rozmistene);
	const hledane = $derived.by(() => {
		const q = filter.trim().toLowerCase();
		if (!q) return null;
		return new Set(
			zarizeni
				.filter((z) =>
					[jmenoZarizeni(z), z.jmeno, z.ip, z.mac, z.vyrobce, z.model, z.sitove_jmeno, z.poznamka, DRUHY[z.druh]].some((t) =>
						t?.toLowerCase().includes(q)
					)
				)
				.map((z) => z.id)
		);
	});
	const ztlumene = (id) => hledane && id !== 'internet' && !hledane.has(id);

	const cary = $derived.by(() => {
		// Bez směrovače (přímé spojení dvou počítačů) je střed tenhle počítač.
		const stred = brana ?? zarizeni.find((z) => z.ja);
		if (!stred) return [];
		const a = mista.get(stred.id);
		if (!a) return [];
		return uzly
			.filter((u) => u.id !== stred.id && mista.has(u.id))
			.map((u) => {
				const b = mista.get(u.id);
				const d = Math.hypot(b[0] - a[0], b[1] - a[1]) || 1;
				const v = [(b[0] - a[0]) / d, (b[1] - a[1]) / d];
				const p = u.id === 'internet' && doma ? doma : (provoz.get(u.id) ?? NIC);
				// Ke směrovači zařízení posílá to, co počítač stahuje; u počítače
				// a internetu je to naopak vůči středu.
				const pod = (x) => (uroven === 2 ? 29 : x.ip && !uroven ? 58 : 44);
				const od = okraj(a, v, pod(stred));
				const po = okraj(b, [-v[0], -v[1]], pod(u));
				return {
					id: u.id,
					a: od,
					b: po,
					v,
					d: Math.max(1, Math.hypot(po[0] - od[0], po[1] - od[1])),
					online: u.online,
					wifi: u.ja && sit.druh === 'wifi',
					keStredu: u.ja ? p.tx : p.rx,
					odStredu: u.ja ? p.rx : p.tx,
					barvy: u.ja ? ['tx', 'rx'] : ['rx', 'tx']
				};
			});
	});

	let platno = $state();
	let barvy = { rx: '#7cc0ff', tx: '#c4a7ff' };
	const klidne = matchMedia('(prefers-reduced-motion: reduce)');
	// Mimo $state: mění se 30× za vteřinu.
	let draha = 0;
	function kresli() {
		const dpr = window.devicePixelRatio || 1;
		const ctx = platno.getContext('2d');
		ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
		ctx.clearRect(0, 0, sirka, vyska);
		ctx.translate(vyrez[0], vyrez[1]);
		for (const c of cary) {
			for (const [i, bps] of [c.keStredu, c.odStredu].entries()) {
				const n = tecek(bps);
				if (!n) continue;
				ctx.fillStyle = barvy[c.barvy[i]];
				ctx.globalAlpha = ztlumene(c.id) ? 0.2 : 1;
				const s = i ? 2.6 : -2.6;
				for (let j = 0; j < n; j++) {
					const t0 = (draha / Math.max(40, c.d) + j / n) % 1;
					const t = (i ? t0 : 1 - t0) * c.d;
					ctx.beginPath();
					ctx.arc(c.a[0] + c.v[0] * t - c.v[1] * s, c.a[1] + c.v[1] * t + c.v[0] * s, 2.1, 0, 7);
					ctx.fill();
				}
			}
		}
		ctx.globalAlpha = 1;
	}
	const jede = $derived(cary.some((c) => c.keStredu >= 1 || c.odStredu >= 1));
	$effect(() => {
		if (!platno || !sirka || !vyska) return;
		const dpr = window.devicePixelRatio || 1;
		platno.width = Math.round(sirka * dpr);
		platno.height = Math.round(vyska * dpr);
		untrack(kresli);
	});
	$effect(() => {
		cary;
		hledane;
		vyrez;
		if (platno && sirka) untrack(kresli);
	});
	$effect(() => {
		if (!jede || !platno || klidne.matches) return;
		let id;
		let minule = performance.now();
		const krok = (t) => {
			id = requestAnimationFrame(krok);
			if (t - minule < 31) return;
			// Po návratu ze skrytého okna se nedohání, co uteklo.
			draha += Math.min(100, t - minule) * 0.075;
			minule = t;
			if (platno) kresli();
		};
		id = requestAnimationFrame(krok);
		return () => cancelAnimationFrame(id);
	});
	$effect(() => {
		if (!platno) return;
		const s = getComputedStyle(platno);
		barvy = {
			rx: s.getPropertyValue('--net-down').trim() || barvy.rx,
			tx: s.getPropertyValue('--net-up').trim() || barvy.tx
		};
	});

	// ── tažení ──
	let tah = null;
	let potazeno = false;
	// Tažení prázdného místa posouvá výřez.
	let chyceno = $state.raw(null);
	function chytPlochu(e) {
		if (e.button !== 0 || priblizeni === 1 || e.target.closest('button')) return;
		chyceno = { x: e.clientX, y: e.clientY, od: vyrez };
	}
	function chyt(e, u) {
		if (e.button !== 0) return;
		potazeno = false;
		tah = { u, x: e.clientX, y: e.clientY, od: mista.get(u.id) };
	}
	function tahni(e) {
		if (chyceno) {
			posun = [chyceno.od[0] + e.clientX - chyceno.x, chyceno.od[1] + e.clientY - chyceno.y];
			return;
		}
		if (!tah) return;
		const dx = e.clientX - tah.x;
		const dy = e.clientY - tah.y;
		if (!potazeno && Math.abs(dx) + Math.abs(dy) < 5) return;
		potazeno = true;
		tazeny = {
			id: tah.u.id,
			p: [
				Math.min(plochaW - 40, Math.max(40, tah.od[0] + dx)),
				Math.min(plochaH - 74, Math.max(30, tah.od[1] + dy))
			]
		};
	}
	function pust() {
		chyceno = null;
		if (tah && tazeny) {
			pamet.zmen(klicSite, tah.u.id, { misto: [tazeny.p[0] / plochaW, tazeny.p[1] / plochaH] }, now());
			zmena++;
		}
		tah = null;
		tazeny = null;
	}
	const presunuto = $derived(uzly.some((u) => u.misto));

	function klik(id) {
		// Konec tažení je taky klik; ten výběr měnit nemá.
		if (potazeno) {
			potazeno = false;
			return;
		}
		vybrane = vybrane === id ? null : id;
	}
	const vybrany = $derived(uzly.find((u) => u.id === vybrane) ?? null);

	function menu(e, z) {
		if (z.druh === 'internet') return;
		openMenu(e, {
			title: jmenoZarizeni(z),
			subtitle: z.ip,
			// Jméno zařízení bývá osobní, do vyhledávače jde jen model a výrobce.
			hledat: [z.model, z.vyrobce],
			items: [
				z.stranka && z.online
					? { label: 'Otevřít stránku zařízení', icon: 'web', run: () => invoke('lan_otevrit', { ip: z.ip }).catch((err) => (chyba = String(err))) }
					: null,
				oddelovac,
				akceKopirovat(z.ip, 'Kopírovat IP adresu'),
				akceKopirovat(z.mac, 'Kopírovat MAC adresu')
			]
		});
	}

	// Seznam po skupinách, kdo v síti teď není, je zvlášť dole.
	const nalezena = $derived(zarizeni.filter((z) => !hledane || hledane.has(z.id)));
	const skupiny = $derived(
		SKUPINY.map(([jmeno], i) => ({
			jmeno,
			clenove: nalezena
				.filter((z) => z.online && skupina(z) === i)
				.toSorted((a, b) => !!b.brana - !!a.brana || b.ja - a.ja || jmenoZarizeni(a).localeCompare(jmenoZarizeni(b), 'cs'))
		})).filter((s) => s.clenove.length)
	);
	const pryc = $derived(nalezena.filter((z) => !z.online).toSorted((a, b) => (b.naposledy ?? 0) - (a.naposledy ?? 0)));
	let prycOtevrene = $state(false);
	let rizika = $state(false);
	const vSiti = $derived(zarizeni.filter((z) => z.online).length);
	const rychlost = (b) => fmtObjem(b) + '/s';
	const sklonuj = (n) => `${n} zařízení`;
</script>

<svelte:window onpointermove={tahni} onpointerup={pust} />

{#snippet radek(z)}
	{@const p = provoz.get(z.id) ?? NIC}
	{@const vyrobce = z.vyrobce_hlasi || z.vyrobce}
	<button class="radek" class:pryc={!z.online} onclick={() => (vybrane = z.id)} oncontextmenu={(e) => menu(e, z)}>
		<LanIkona druh={z.druh} size={18} />
		<span class="hl">
			<span class="jm">{jmenoZarizeni(z)}{#if z.nove}<span class="nove">nové</span>{/if}</span>
			<span class="pod">
				<span class="value-mono">{z.ip}</span>
				{#if z.ja}· tenhle počítač
				{:else if !z.online && z.naposledy}· {pred(z.naposledy, ted)}
				{:else if vyrobce && vyrobce !== jmenoZarizeni(z)}· {vyrobce}{/if}
			</span>
		</span>
		<span class="value-mono cisla">
			{#if p.rx >= 1000}<span class="down">↓ {rychlost(p.rx)}</span>{/if}
			{#if p.tx >= 1000}<span class="up">↑ {rychlost(p.tx)}</span>{/if}
		</span>
	</button>
{/snippet}

{#if prehled && !sit}
	<p class="prazdno">{chyba || 'Tenhle počítač teď v žádné místní síti není.'}</p>
{:else}
	<div class="lan">
		<!-- svelte-ignore a11y_no_static_element_interactions -->
		<div
			class="graf"
			class:posuvny={priblizeni > 1}
			class:chyceno
			bind:clientWidth={sirka}
			bind:clientHeight={vyska}
			onwheel={kolecko}
			onpointerdown={chytPlochu}
		>
			<svg aria-hidden="true">
				<g transform="translate({vyrez[0]} {vyrez[1]})">
				{#each cary as c (c.id)}
					<line
						class:pryc={!c.online}
						class:wifi={c.wifi}
						class:vybrana={vybrane === c.id}
						class:ztlum={ztlumene(c.id)}
						x1={c.a[0]}
						y1={c.a[1]}
						x2={c.b[0]}
						y2={c.b[1]}
					/>
					{#each [c.a, c.b] as p, i (i)}
						<circle class="konec" class:pryc={!c.online} class:ztlum={ztlumene(c.id)} cx={p[0]} cy={p[1]} r="3" />
					{/each}
				{/each}
				</g>
			</svg>
			<canvas bind:this={platno}></canvas>
			<div class="vrstva" style:transform="translate({vyrez[0]}px, {vyrez[1]}px)">
			{#each uzly as u (u.id)}
				{@const p = mista.get(u.id)}
				{#if p}
					<button
						class="uzel"
						class:pryc={!u.online}
						class:ja={u.ja}
						class:vybrany={vybrane === u.id}
						class:ztlum={ztlumene(u.id)}
						class:husto={uroven === 2}
						style:left="{p[0]}px"
						style:top="{p[1]}px"
						title={uroven ? `${jmenoZarizeni(u)} ${u.ip}` : null}
						onpointerdown={(e) => chyt(e, u)}
						onclick={() => klik(u.id)}
						oncontextmenu={(e) => menu(e, u)}
					>
						<span class="ikona"><LanIkona druh={u.druh} size={20} /></span>
						<span class="popis">
							<span class="jm">{jmenoZarizeni(u)}</span>
							{#if u.ip && !uroven}<span class="ip value-mono">{u.ip}</span>{/if}
						</span>
						{#if u.nove && uroven < 2}<span class="nove">nové</span>{/if}
					</button>
				{/if}
			{/each}

			</div>

			<div class="lupa">
				{#if priblizeni > 1}
					<button title="Celá síť" aria-label="Celá síť" onclick={() => (priblizeni = 1)}><Maximize size={14} /></button>
				{/if}
				<button title="Oddálit" aria-label="Oddálit" disabled={priblizeni === 1} onclick={() => pribliz(1 / 1.4)}><Minus size={14} /></button>
				<button title="Přiblížit (kolečkem myši)" aria-label="Přiblížit" disabled={priblizeni === NEJBLIZ} onclick={() => pribliz(1.4)}><Plus size={14} /></button>
			</div>
			<div class="legenda label-tech">
				<span><i class="rx"></i> staženo</span>
				<span><i class="tx"></i> odesláno</span>
				<span title="Co si posílají ostatní zařízení mezi sebou, z tohohle počítače vidět není. Přepínače a přístupové body mezi zařízeními Windows nevidí, proto v grafu nejsou.">
					provoz tohohle počítače{doma ? ', k internetu celá domácnost' : ''}
				</span>
				{#if zarizeni.length > strop}<span>dalších {zarizeni.length - strop} jen v seznamu</span>{/if}
			</div>
			{#if presunuto}
				<button
					class="srovnat"
					onclick={() => {
						pamet.srovnej(klicSite, now());
						zmena++;
					}}><RotateCcw size={13} /> Srovnat</button
				>
			{/if}
		</div>

		<aside>
			{#if vybrany && sit}
				<LanDetail
					z={vybrany}
					{sit}
					{zarizeni}
					{ted}
					{doma}
					brana={brana?.online ? brana.ip : null}
					{ikony}
					{bezIkony}
					{nacti}
					{onaplikace}
					{onmapa}
					provoz={provoz.get(vybrany.id) ?? NIC}
					onzpet={() => (vybrane = null)}
					onvyber={(id) => (vybrane = id)}
					onupravit={(zmeny) => {
						pamet.zmen(klicSite, vybrany.id, zmeny, now());
						zmena++;
					}}
					onzapomen={() => {
						pamet.zapomen(klicSite, vybrany.mac, now());
						vybrane = null;
						zmena++;
					}}
				/>
			{:else if sit}
				<header>
					<div>
						{#if prehled.site.length > 1}
							<select
								aria-label="Síť"
								value={prehled.vybrana}
								onchange={(e) => {
									chci = Number(e.currentTarget.value);
									vybrane = null;
								}}
							>
								{#each prehled.site as s (s.index)}<option value={s.index}>{s.jmeno || s.adapter}</option>{/each}
							</select>
						{:else}
							<h2>{sit.jmeno || sit.adapter}</h2>
						{/if}
						<p class="label-tech">{sklonuj(zarizeni.length)} · {vSiti} v síti</p>
					</div>
					<button class="hledat" disabled={hleda} onclick={() => hledej()}>
						{#if hleda}
							<span class="toci"><LoaderCircle size={14} /></span>
							{prehled.hleda[1] && prehled.hleda[0] < prehled.hleda[1]
								? `${Math.round((prehled.hleda[0] / prehled.hleda[1]) * 100)} %`
								: 'jména…'}
						{:else}
							<Radar size={14} /> Prohledat
						{/if}
					</button>
				</header>
				{#if sit.kategorie === 0}
					<p class="varuj"><TriangleAlert size={13} /> Windows má tuhle síť za veřejnou, proto se sama neprohledává.</p>
				{/if}
				{#if chyba}<p class="chyba">{chyba}</p>{/if}
				<div class="seg" use:posuvne>
					<button class:on={!rizika} aria-pressed={!rizika} onclick={() => (rizika = false)}>Zařízení</button>
					<button class:on={rizika} aria-pressed={rizika} onclick={() => (rizika = true)}>Rizika</button>
				</div>
				{#if rizika}
					<div class="telo">
						<LanRizika {zarizeni} smerovac={ptatSe} onvyber={(id) => (vybrane = id)} onzmena={nactiPrehled} />
					</div>
				{:else}
				<div class="telo">
					{#each skupiny as s (s.jmeno)}
						<h3 class="label-tech"><span>// {s.jmeno}</span><span>{s.clenove.length}</span></h3>
						<ul>
							{#each s.clenove as z (z.id)}<li>{@render radek(z)}</li>{/each}
						</ul>
					{:else}
						{#if !pryc.length}<p class="nic">{hledane ? 'Nic neodpovídá hledání.' : 'Zatím nikdo.'}</p>{/if}
					{/each}
					{#if pryc.length}
						{@const otevrene = prycOtevrene || !!hledane}
						<button class="skupina label-tech" aria-expanded={otevrene} onclick={() => (prycOtevrene = !prycOtevrene)}>
							<span class="sipka" class:dolu={otevrene}><ChevronRight size={13} /></span>
							<span>teď mimo síť</span><span>{pryc.length}</span>
						</button>
						{#if otevrene}
							<ul transition:rozbal>
								{#each pryc as z (z.id)}<li>{@render radek(z)}</li>{/each}
							</ul>
						{/if}
					{/if}
				</div>
				{/if}
				{#if prehled.hledano_ts}
					<p class="kdy label-tech">prohledáno {pred(prehled.hledano_ts, ted)}</p>
				{/if}
			{:else}
				<p class="nic">{chyba || 'Načítám…'}</p>
			{/if}
		</aside>
	</div>
{/if}

<style>
	.lan {
		display: grid;
		grid-template-columns: minmax(0, 1fr) clamp(380px, 37%, 500px);
		gap: 14px;
		flex: 1;
		min-height: 0;
	}
	.graf,
	aside {
		border: 1px dashed var(--border);
		border-radius: var(--radius);
		background: var(--surface);
	}
	.graf {
		position: relative;
		overflow: hidden;
		user-select: none;
	}
	/* Hlavička stojí, posouvá se jen obsah pod ní. */
	aside {
		display: flex;
		flex-direction: column;
		min-height: 0;
		padding: 14px 0 0 14px;
		overflow: hidden;
	}
	.telo {
		flex: 1;
		min-height: 0;
		overflow-y: auto;
		padding: 0 14px 14px 0;
	}
	h3,
	.skupina {
		display: flex;
		align-items: center;
		gap: 4px;
		width: 100%;
		margin: 14px 0 4px;
		padding: 0 8px 4px;
		border: 0;
		border-bottom: 1px solid var(--border);
		background: none;
		font-weight: 500;
		text-align: left;
	}
	h3:first-child {
		margin-top: 4px;
	}
	.skupina {
		cursor: pointer;
	}
	h3 span:last-child,
	.skupina span:last-child {
		margin-left: auto;
	}
	.sipka {
		display: inline-flex;
		transition: transform 160ms ease;
	}
	.sipka.dolu {
		transform: rotate(90deg);
	}
	svg,
	canvas {
		position: absolute;
		inset: 0;
		width: 100%;
		height: 100%;
		pointer-events: none;
	}
	line {
		stroke: #fff;
		stroke-width: 1.2;
		opacity: 0.32;
		transition: opacity 160ms ease;
	}
	line.wifi {
		stroke-dasharray: 5 5;
	}
	line.vybrana {
		opacity: 0.85;
	}
	line.pryc {
		opacity: 0.1;
	}
	.konec {
		fill: var(--ok);
	}
	.konec.pryc {
		fill: var(--text-faint);
	}
	line.ztlum,
	.konec.ztlum {
		opacity: 0.08;
	}
	.uzel {
		position: absolute;
		display: flex;
		flex-direction: column;
		align-items: center;
		width: 116px;
		/* Střed ikony leží v bodě uzlu. */
		margin: -21px 0 0 -58px;
		padding: 0;
		border: 0;
		background: none;
		color: var(--text);
		font: inherit;
		cursor: pointer;
		touch-action: none;
		outline: none;
		transition: opacity 160ms ease;
	}
	.ikona {
		display: grid;
		place-items: center;
		width: 42px;
		height: 42px;
		border: 1px solid var(--border-strong);
		border-radius: var(--radius);
		background: #1b1c22;
		transition: border-color 140ms ease;
	}
	.uzel.ja .ikona {
		border-color: rgba(255, 255, 255, 0.55);
	}
	.uzel:hover .ikona,
	.uzel:focus-visible .ikona {
		border-color: rgba(255, 255, 255, 0.5);
	}
	.uzel.vybrany .ikona {
		border-color: #fff;
		box-shadow: 0 0 0 3px rgba(255, 255, 255, 0.14);
	}
	.uzel.pryc {
		color: var(--text-faint);
	}
	.uzel.ztlum {
		opacity: 0.2;
	}
	.popis {
		display: flex;
		flex-direction: column;
		align-items: center;
		max-width: 100%;
		margin-top: 3px;
		line-height: 1.25;
		text-shadow:
			0 0 3px #0f1014,
			0 0 3px #0f1014;
	}
	.husto .popis {
		display: none;
	}
	.uzel .jm {
		max-width: 100%;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-size: var(--fs-2xs);
	}
	.uzel .ip {
		font-size: var(--fs-3xs);
		color: var(--text-dim);
	}
	.uzel.pryc .ip {
		color: var(--text-faint);
	}
	.nove {
		padding: 0 5px;
		border: 1px solid var(--border-strong);
		border-radius: 999px;
		background: #1b1c22;
		color: var(--text);
		font-size: var(--fs-3xs);
		line-height: 1.4;
	}
	.uzel .nove {
		position: absolute;
		top: -8px;
		left: 72px;
	}
	.radek .nove {
		margin-left: 6px;
	}
	.legenda {
		position: absolute;
		left: 12px;
		bottom: 10px;
		display: flex;
		max-width: calc(100% - 24px);
		overflow: hidden;
		white-space: nowrap;
		gap: 14px;
		padding: 4px 9px;
		border-radius: var(--radius-sm);
		background: rgba(20, 21, 26, 0.8);
		color: var(--text-dim);
	}
	.legenda span {
		overflow: hidden;
		text-overflow: ellipsis;
		flex: none;
	}
	.legenda span:nth-child(3) {
		flex: 0 1 auto;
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
	.vrstva {
		position: absolute;
		inset: 0;
	}
	.graf.posuvny {
		cursor: grab;
	}
	.graf.chyceno {
		cursor: grabbing;
	}
	.lupa {
		position: absolute;
		top: 12px;
		right: 12px;
		display: flex;
		gap: 4px;
	}
	.lupa button {
		display: grid;
		place-items: center;
		width: 28px;
		height: 28px;
		padding: 0;
		border: 1px solid var(--border-strong);
		border-radius: var(--radius-sm);
		background: #1b1c22;
		color: var(--text);
		cursor: pointer;
	}
	.lupa button:hover:not(:disabled) {
		border-color: rgba(255, 255, 255, 0.5);
	}
	.lupa button:disabled {
		color: var(--text-faint);
		cursor: default;
	}
	.seg {
		display: flex;
		gap: 2px;
		margin: 0 14px 10px 0;
		padding: 2px;
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
	}
	.seg button {
		flex: 1;
		padding: 4px 6px;
		border: 0;
		border-radius: var(--radius-sm);
		background: none;
		color: var(--text-dim);
		font: inherit;
		font-size: var(--fs-sm);
		cursor: pointer;
	}
	.seg button:hover,
	.seg button.on {
		color: var(--text);
	}
	.srovnat,
	.hledat {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		padding: 5px 10px;
		border: 1px solid var(--border-strong);
		border-radius: var(--radius-sm);
		background: #1b1c22;
		color: var(--text);
		font: inherit;
		font-size: var(--fs-sm);
		cursor: pointer;
	}
	.srovnat {
		position: absolute;
		left: 12px;
		top: 12px;
	}
	.hledat:disabled {
		color: var(--text-dim);
		cursor: default;
	}
	.toci {
		display: inline-flex;
		animation: toci 1s linear infinite;
	}
	@keyframes toci {
		to {
			transform: rotate(360deg);
		}
	}
	aside header {
		display: flex;
		align-items: flex-start;
		justify-content: space-between;
		gap: 10px;
		margin: 0 14px 8px 0;
	}
	h2 {
		margin: 0;
		font-size: 1rem;
		font-weight: 600;
	}
	header p {
		margin: 2px 0 0;
	}
	select {
		max-width: 200px;
		padding: 3px 6px;
		border: 1px solid var(--border-strong);
		border-radius: var(--radius-sm);
		background: #1b1c22;
		color: var(--text);
		font: inherit;
	}
	ul {
		list-style: none;
		margin: 0;
		padding: 0;
	}
	.radek {
		display: flex;
		align-items: center;
		gap: 10px;
		width: 100%;
		padding: 6px 8px;
		border: 0;
		border-radius: var(--radius-sm);
		background: none;
		color: var(--text);
		font: inherit;
		text-align: left;
		cursor: pointer;
	}
	.radek:hover {
		background: var(--surface-hover);
	}
	.radek.pryc {
		color: var(--text-faint);
	}
	.hl {
		display: flex;
		flex-direction: column;
		flex: 1;
		min-width: 0;
	}
	.hl .jm {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-size: var(--fs-md);
	}
	.pod {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-size: var(--fs-2xs);
		color: var(--text-dim);
	}
	.radek.pryc .pod {
		color: var(--text-faint);
	}
	.cisla {
		display: flex;
		flex-direction: column;
		align-items: flex-end;
		font-size: var(--fs-2xs);
		white-space: nowrap;
	}
	.down {
		color: var(--net-down);
	}
	.up {
		color: var(--net-up);
	}
	.varuj,
	.chyba,
	.nic,
	.kdy {
		margin: 6px 0;
		font-size: var(--fs-sm);
	}
	.varuj {
		display: flex;
		align-items: center;
		gap: 6px;
		color: var(--warn);
	}
	.chyba {
		color: var(--danger);
	}
	.nic,
	.prazdno {
		color: var(--text-dim);
	}
	.kdy {
		margin: 0;
		padding: 7px 8px;
		border-top: 1px solid var(--border);
		font-size: var(--fs-2xs);
	}
</style>
