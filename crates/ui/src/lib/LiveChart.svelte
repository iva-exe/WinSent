<script>
	// Živý časový graf s historií (uPlot, DESIGN.md kap. 7).
	//
	// Interakce:
	//  • kolečko        = posun v čase (dolů = do minulosti); u přítomnosti
	//                     snap na živě — v minulosti se view nehýbe
	//  • Ctrl+kolečko   = zoom (30 s – 1 h)
	//  • klik na šipku  = přejít na incident v Incidents
	//  • klik do grafu  = zámek na bod v čase (linka + tečka na křivce,
	//                     nezávislé na myši); přepíše se dalším klikem,
	//                     ruší se klikem mimo graf
	//  • hover          = linka + dutá tečka s borderem v barvě zátěže
	// Režimy: procentní (cpu/ram/gpu/sys, gradient dle zátěže) a 'net'
	// (dvě série: download --net-down, upload --net-up, dynamická osa).
	//
	// `sloupce` = místo křivky sloupce objemu: values/values2 jsou bajty
	// přijaté a odeslané v desetisekundových kbelících a sčítají se podle
	// přiblížení. Sloupec je rozdělený v poměru stažené : odeslané.
	import uPlot from 'uplot';
	import 'uplot/dist/uPlot.min.css';
	import { onMount, untrack } from 'svelte';
	import { TERMO, ZATEZ, GRADIENT_ZATEZE, barvaTermo, fmtBps, fmtObjem } from '$lib/barvy.js';
	import { Osa } from '$lib/osa.svelte.js';

	// Popisky časové osy po česku, uPlot má jinak americké „12/24/26 3:59pm".
	// Sloupce: krok, běžný popisek, dodatek při změně roku/měsíce/dne/hodiny/minuty/vteřiny, režim.
	const CASY = [
		[31536000, '{YYYY}', null, null, null, null, null, null, 1],
		[2419200, '{M}/{YYYY}', null, null, null, null, null, null, 1],
		[86400, '{D}. {M}.', '\n{YYYY}', null, null, null, null, null, 1],
		[60, '{H}:{mm}', '\n{D}. {M}.', null, '\n{D}. {M}.', null, null, null, 1],
		[0.001, ':{ss}', '\n{D}. {M}. {H}:{mm}', null, '\n{D}. {M}. {H}:{mm}', null, '\n{H}:{mm}', null, 1]
	];

	let {
		ts = [],
		values = [],
		values2 = null,
		mode = 'sys',
		pinned = null,
		labels = ['stahování', 'odesílání'],
		// Incidenty na časové ose: [{ ts, kind }] — trojúhelníček dole
		// (zásek žlutě, pád/BSOD červeně) + tečkovaná svislice.
		markers = [],
		// Sdílená osa (víc grafů pod sebou, pruh sekcí); bez ní má graf svou.
		osa = null,
		// Přítomnost pro řady, které nemají bod každou vteřinu.
		ted = null,
		vyska = 240,
		sloupce = false,
		// Odkdy se měří (jen sloupce) — dřív je „neměřeno", ne nula.
		mereno_od = null,
		// Jeden z grafů pod sebou: čáru kurzoru, zámku a ukazatele kreslí
		// společný obal, tady zůstane jen křivka.
		vSade = false,
		// V sadě má popsanou časovou osu jen poslední graf.
		casovaOsa = true,
		// Nejmenší rozsah osy sítě v bajtech.
		yMin = 1024 * 1024,
		// Text štítku zámku; bez něj čas.
		popisZamku = null,
		onhover = () => {},
		onpin = () => {},
		// Klik na šipku incidentu na časové ose.
		onmarker = () => {}
	} = $props();

	const SPAN_MIN = 30;
	const SPAN_MAX = 86400; // 24 h — osa vždy pokrývá poslední den

	let el;
	let u;
	let pinLineEl;
	let pinDotEl;
	let pinLabelEl;

	// Osa se po dobu života grafu nemění, jen její obsah.
	const osaO = untrack(() => osa) ?? new Osa();

	let panFrac = $state({ left: 0, width: 1 });
	// V sadě grafů přijde režim s každým vzorkem v novém objektu. Odvozená
	// hodnota pustí dál jen skutečnou změnu; bez ní se graf každou vteřinu
	// celý zboural a postavil znovu (a panel s posuvem skočil nahoru).
	const rezim = $derived(mode);
	const isNet = $derived(rezim === 'net' || sloupce);
	// Teploty: osa ve °C a vlastní tepelná škála barev.
	const isTemp = $derived(rezim === 'temp');
	const follow = $derived(osaO.konec === null);
	const zoomT = $derived(
		(Math.log(SPAN_MAX) - Math.log(osaO.span)) / (Math.log(SPAN_MAX) - Math.log(SPAN_MIN))
	);

	function cssVar(name) {
		return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
	}
	function hexToRgb(hex) {
		const v = hex.replace('#', '');
		const n = parseInt(v.length === 3 ? v.replace(/./g, (c) => c + c) : v, 16);
		return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
	}
	const rgba = ([r, g, b], a) => `rgba(${r}, ${g}, ${b}, ${a})`;
	const lerp = (c1, c2, t) => c1.map((v, i) => Math.round(v + (c2[i] - v) * t));

	// Barvy zátěže a incidentů — čtou se jednou v build(), ne při každém
	// kreslení. Graf se kreslí s každým vzorkem a getComputedStyle
	// uprostřed kreslení vynutí přepočet stylů celé stránky.
	//
	// Za běhu se nemění: app.css je má na :root napevno a nic je
	// nepřepíná (žádné téma, prefers-color-scheme ani setProperty).
	// Barvy os a sítě se v build() braly jednou odjakživa, tyhle teď
	// stejně. Kdyby jednou přibylo přepínání vzhledu, musí po něm
	// proběhnout build() znovu.
	let barvy;

	// Zastávky zátěže z $lib/barvy.js — tytéž jako čísla v tabulkách
	// a malé grafy na Home. Barva zůstává tady jako rgba z :root, kvůli
	// průhlednosti výplně.
	const [Z_OK, Z_WARN, Z_DANGER] = ZATEZ;

	function colorForLoad(v) {
		const { ok, warn, danger } = barvy;
		if (v == null) return rgba(ok, 1);
		if (v <= Z_OK) return rgba(ok, 1);
		if (v <= Z_WARN) return rgba(lerp(ok, warn, (v - Z_OK) / (Z_WARN - Z_OK)), 1);
		if (v <= Z_DANGER) return rgba(lerp(warn, danger, (v - Z_WARN) / (Z_DANGER - Z_WARN)), 1);
		return rgba(danger, 1);
	}

	function loadGradient(uu, alpha) {
		const yMin = uu.valToPos(0, 'y', true);
		const yMax = uu.valToPos(100, 'y', true);
		const g = uu.ctx.createLinearGradient(0, yMin, 0, yMax);
		for (const [poloha, jmeno] of GRADIENT_ZATEZE) g.addColorStop(poloha, rgba(barvy[jmeno], alpha));
		return g;
	}

	function termoGradient(uu, alpha) {
		const od = TERMO[0][0];
		const rozsah = TERMO[TERMO.length - 1][0] - od;
		const g = uu.ctx.createLinearGradient(
			0,
			uu.valToPos(od, 'y', true),
			0,
			uu.valToPos(od + rozsah, 'y', true)
		);
		for (const [c, barva] of TERMO) g.addColorStop((c - od) / rozsah, rgba(barva, alpha));
		return g;
	}
	const gradient = (uu, alpha) => (isTemp ? termoGradient(uu, alpha) : loadGradient(uu, alpha));

	const lastTs = () => ted ?? (ts.length ? ts[ts.length - 1] : null);

	// ── Sloupce ──
	// Krok, na který se kbelíky sečtou, drží sloupec široký aspoň 7 px.
	const KROKY = [10, 30, 60, 120, 300, 600, 900, 1800, 3600];
	let agr = { krok: 0, t: [], rx: [], soucet: [] };

	function krokSloupce() {
		const px = Math.max(u?.over.clientWidth ?? el?.clientWidth ?? 600, 60);
		return KROKY.find((k) => k >= (osaO.span * 7) / px) ?? KROKY[KROKY.length - 1];
	}

	function secti(krok) {
		const t = [];
		const rx = [];
		const soucet = [];
		for (let i = 0; i < ts.length; i++) {
			const k = Math.floor(ts[i] / krok) * krok;
			if (t[t.length - 1] !== k) {
				t.push(k);
				rx.push(0);
				soucet.push(0);
			}
			rx[rx.length - 1] += values[i];
			soucet[soucet.length - 1] += values[i] + (values2?.[i] ?? 0);
		}
		return { krok, t, rx, soucet };
	}

	/// Sloupec v čase t: { od, do, rx, tx }.
	function sloupecV(t) {
		const od = Math.floor(t / agr.krok) * agr.krok;
		const i = lowerBound(agr.t, od);
		const je = agr.t[i] === od;
		return {
			od,
			do: od + agr.krok,
			rx: je ? agr.rx[i] : 0,
			tx: je ? agr.soucet[i] - agr.rx[i] : 0
		};
	}

	function drawSloupce(uu) {
		const ctx = uu.ctx;
		const { left, top, width, height } = uu.bbox;
		const dpr = window.devicePixelRatio || 1;
		const y0 = uu.valToPos(0, 'y', true);
		const vybrany = pinned == null ? null : Math.floor(pinned / agr.krok) * agr.krok;
		ctx.save();
		ctx.beginPath();
		ctx.rect(left, top, width, height);
		ctx.clip();
		const xMin = uu.scales.x.min;
		const xMax = uu.scales.x.max;
		for (let i = lowerBound(agr.t, xMin - agr.krok); i < agr.t.length && agr.t[i] < xMax; i++) {
			if (!agr.soucet[i]) continue;
			const x1 = Math.round(uu.valToPos(agr.t[i], 'x', true) + dpr);
			const x2 = Math.round(uu.valToPos(agr.t[i] + agr.krok, 'x', true));
			const w = Math.max(x2 - x1, dpr);
			const yS = uu.valToPos(agr.soucet[i], 'y', true);
			const yR = uu.valToPos(agr.rx[i], 'y', true);
			ctx.globalAlpha = vybrany == null || vybrany === agr.t[i] ? 0.9 : 0.4;
			ctx.fillStyle = barvy.netDown;
			// I drobný provoz musí být vidět — aspoň jeden pixel.
			ctx.fillRect(x1, Math.min(yR, y0 - dpr), w, Math.max(y0 - yR, dpr));
			ctx.fillStyle = barvy.netUp;
			if (yR - yS >= 0.5) ctx.fillRect(x1, yS, w, yR - yS);
		}
		ctx.restore();
	}

	function chartData() {
		if (sloupce) {
			agr = secti(krokSloupce());
			return agr.t.length ? [agr.t, agr.soucet] : [[lastTs() ?? 0], [0]];
		}
		if (!ts.length) return isNet ? [[lastTs() ?? 0], [null], [null]] : [[lastTs() ?? 0], [null]];
		return isNet ? [ts, values, values2 ?? []] : [ts, values];
	}

	function applyScale() {
		const last = lastTs();
		if (!u || last == null) return;
		const end = osaO.konec ?? last;
		// Jiné přiblížení = jinak široké sloupce.
		if (sloupce && krokSloupce() !== agr.krok) u.setData(chartData(), false);
		u.setScale('x', { min: end - osaO.span, max: end });

		const histStart = last - SPAN_MAX;
		panFrac = {
			left: Math.max(0, (end - osaO.span - histStart) / SPAN_MAX),
			width: Math.min(1, osaO.span / SPAN_MAX)
		};
		positionPin();
	}

	// Zámek: svislá linka + tečka na křivce + štítek s časem.
	function positionPin() {
		if (!u || !pinLineEl) return;
		if (pinned == null) {
			pinLineEl.style.display = 'none';
			pinDotEl.style.display = 'none';
			pinLabelEl.style.display = 'none';
			return;
		}
		const x = u.valToPos(pinned, 'x', false);
		if (x < 0 || x > u.over.clientWidth) {
			pinLineEl.style.display = 'none';
			pinDotEl.style.display = 'none';
			pinLabelEl.style.display = 'none';
			return;
		}
		// V sadě kreslí linku se štítkem společný obal přes všechny grafy.
		pinLineEl.style.display = vSade ? 'none' : 'block';
		pinLineEl.style.left = `${x}px`;

		// Štítek s časem zámku — přilepený k lince, u krajů se přetočí.
		pinLabelEl.style.display = vSade ? 'none' : 'block';
		pinLabelEl.textContent = `⌖ ${popisZamku ?? new Date(pinned * 1000).toLocaleTimeString('cs-CZ')}`;
		const flip = x > u.over.clientWidth - (popisZamku ? 130 : 78);
		pinLabelEl.style.left = `${x}px`;
		pinLabelEl.style.transform = flip ? 'translateX(calc(-100% - 6px))' : 'translateX(6px)';

		// Tečka na hodnotě primární série (u sítě na downloadu).
		const i = sloupce ? null : nearestIdx(pinned);
		const v = i != null ? values[i] : null;
		if (v == null) {
			pinDotEl.style.display = 'none';
			return;
		}
		const y = u.valToPos(v, 'y', false);
		pinDotEl.style.display = 'block';
		pinDotEl.style.left = `${x}px`;
		pinDotEl.style.top = `${y}px`;
		pinDotEl.style.borderColor = isNet
			? barvy.netDown
			: isTemp
				? barvaTermo(v)
				: colorForLoad(v);
	}

	// Tečky = jednotlivé naměřené vzorky. Ukazují se jen při skutečném
	// přiblížení.
	//
	// uPlot je ve výchozím stavu rozsvěcí podle hustoty dat: když je
	// v okně málo bodů na jeho šířku, nakreslí je. Jenže historie starší
	// než hodina je v desetisekundových kbelících a po výpadku měření
	// v okně nemusí být skoro nic — „málo bodů" tedy nastane i na
	// širokém okně a tečky naskakovaly odzoomované, kde nedávají smysl
	// a jen se hádají s křivkou. Rozhoduje proto přiblížení; hustota je
	// až druhá podmínka, aby z natěsnaných teček nebyla čára z puntíků.
	const TECKY_DO = 120;

	function ukazTecky(uu, _si, i0, i1) {
		if (osaO.span > TECKY_DO) return false;
		const sirka = uu.bbox.width / (window.devicePixelRatio || 1);
		return (i1 - i0) * 9 <= sirka;
	}

	// Šrafování úseků bez měření: mezera > 30 s mezi vzorky (kaskáda
	// dává max 10s buckety uvnitř dne) = služba neběžela.
	let hatchPat = null;
	function hatchPattern(ctx, dpr) {
		if (!hatchPat) {
			const c = document.createElement('canvas');
			const s = Math.round(8 * dpr);
			c.width = s;
			c.height = s;
			const g = c.getContext('2d');
			g.strokeStyle = 'rgba(255,255,255,0.07)';
			g.lineWidth = dpr;
			g.beginPath();
			g.moveTo(-2, s + 2);
			g.lineTo(s + 2, -2);
			g.stroke();
			hatchPat = ctx.createPattern(c, 'repeat');
		}
		return hatchPat;
	}

	function lowerBound(arr, v) {
		let lo = 0;
		let hi = arr.length;
		while (lo < hi) {
			const mid = (lo + hi) >> 1;
			if (arr[mid] < v) lo = mid + 1;
			else hi = mid;
		}
		return lo;
	}

	// Teploty disků se měří po půl minutě, díra je až delší pauza.
	const maxKrok = () => (isTemp ? 90 : 30);

	// Kde se neměřilo, tam křivka není: spojnice by tvrdila hodnoty,
	// které nikdo nenaměřil (celou noc 50 °C u vypnutého počítače).
	function preruseni(uu, _si, i0, i1, nullove) {
		const mezera = maxKrok();
		const xs = uu.data[0];
		const out = [...nullove];
		for (let i = i0; i < i1; i++) {
			if (xs[i + 1] - xs[i] <= mezera) continue;
			out.push([Math.round(uu.valToPos(xs[i], 'x', true)), Math.round(uu.valToPos(xs[i + 1], 'x', true))]);
		}
		return out.sort((a, b) => a[0] - b[0]);
	}

	function drawGaps(uu) {
		const ctx = uu.ctx;
		const { left, top, width, height } = uu.bbox;
		const dpr = window.devicePixelRatio || 1;
		const xMin = uu.scales.x.min;
		const xMax = uu.scales.x.max;
		const gaps = [];
		const mezera = maxKrok();
		if (sloupce) {
			// Řada sloupců vynechává úseky bez provozu, to díra není.
			if (mereno_od != null && mereno_od > xMin) gaps.push([xMin, mereno_od]);
		} else if (!ts.length) {
			gaps.push([xMin, xMax]);
		} else {
			if (ts[0] > xMin + 1) gaps.push([xMin, ts[0]]);
			let i = Math.max(0, lowerBound(ts, xMin) - 1);
			for (; i < ts.length - 1 && ts[i] <= xMax; i++) {
				if (ts[i + 1] - ts[i] > mezera) gaps.push([ts[i], ts[i + 1]]);
			}
			if (ts[ts.length - 1] < xMax - mezera) gaps.push([ts[ts.length - 1], xMax]);
		}
		if (!gaps.length) return;
		ctx.save();
		ctx.fillStyle = hatchPattern(ctx, dpr);
		for (const [a, b] of gaps) {
			const x1 = Math.max(left, uu.valToPos(Math.max(a, xMin), 'x', true));
			const x2 = Math.min(left + width, uu.valToPos(Math.min(b, xMax), 'x', true));
			if (x2 - x1 > 2) {
				ctx.fillRect(x1, top, x2 - x1, height);
			}
		}
		ctx.restore();
	}

	// Spodní čára: grafy v sadě stojí těsně pod sebou a bez ní není
	// poznat, kde jeden končí.
	function drawNula(uu) {
		const { left, width } = uu.bbox;
		const dpr = window.devicePixelRatio || 1;
		const y = Math.round(uu.valToPos(uu.scales.y.min, 'y', true));
		uu.ctx.fillStyle = 'rgba(255,255,255,0.32)';
		uu.ctx.fillRect(left, y, width, dpr);
	}

	// Markery incidentů — kreslí se přímo do canvasu grafu (draw hook),
	// takže drží pozici při pan/zoomu bez DOM overlaye.
	function drawMarkers(uu) {
		if (!markers.length) return;
		const ctx = uu.ctx;
		const { left, top, width, height } = uu.bbox;
		const dpr = window.devicePixelRatio || 1;
		const { warnCss: warn, dangerCss: danger } = barvy;
		ctx.save();
		for (const m of markers) {
			const x = uu.valToPos(m.ts, 'x', true);
			if (x < left || x > left + width) continue;
			const color = m.kind === 'stall' ? warn : danger;
			ctx.strokeStyle = color;
			ctx.globalAlpha = 0.3;
			ctx.lineWidth = dpr;
			ctx.setLineDash([2 * dpr, 4 * dpr]);
			ctx.beginPath();
			ctx.moveTo(x, top);
			ctx.lineTo(x, top + height);
			ctx.stroke();
			ctx.setLineDash([]);
			ctx.globalAlpha = 1;
			const s = 5 * dpr;
			ctx.fillStyle = color;
			ctx.beginPath();
			ctx.moveTo(x, top + height - s);
			ctx.lineTo(x - s * 0.8, top + height);
			ctx.lineTo(x + s * 0.8, top + height);
			ctx.closePath();
			ctx.fill();
		}
		ctx.restore();
	}

	function nearestIdx(t) {
		if (!ts.length) return null;
		// binární hledání nejbližšího času
		let lo = 0;
		let hi = ts.length - 1;
		while (lo < hi) {
			const mid = (lo + hi) >> 1;
			if (ts[mid] < t) lo = mid + 1;
			else hi = mid;
		}
		if (lo > 0 && Math.abs(ts[lo - 1] - t) < Math.abs(ts[lo] - t)) lo -= 1;
		return lo;
	}

	// ── Pan/zoom s rAF throttlingem: wheel eventy chodí rychleji než
	// stíhá překreslení; deltu akumulujeme a aplikujeme 1× za snímek.
	let pendingPan = 0;
	let pendingZoom = 0;
	let rafId = null;

	function setEnd(end) {
		const last = lastTs();
		if (last == null) return;
		// Osa reflektuje posledních 24 h — scrollovat jde i do úseků,
		// kde se neměřilo (ty jsou vyšrafované).
		end = Math.max(Math.min(end, last), last - SPAN_MAX + osaO.span);
		osaO.konec = end >= last - 0.5 ? null : end;
	}

	function flushView() {
		rafId = null;
		const last = lastTs();
		if (last == null) return;
		if (pendingZoom !== 0) {
			const f = Math.pow(1.25, pendingZoom);
			osaO.span = Math.round(Math.min(SPAN_MAX, Math.max(SPAN_MIN, osaO.span * f)));
			pendingZoom = 0;
		}
		if (pendingPan !== 0) {
			setEnd((osaO.konec ?? last) + pendingPan);
			pendingPan = 0;
		}
		applyScale();
	}

	function scheduleFlush() {
		if (rafId == null) rafId = requestAnimationFrame(flushView);
	}

	function onWheel(e) {
		e.preventDefault();
		if (e.ctrlKey) {
			pendingZoom += e.deltaY > 0 ? 1 : -1;
		} else {
			pendingPan += osaO.span * 0.12 * (e.deltaY > 0 ? -1 : 1);
		}
		scheduleFlush();
	}

	// Pan tažením: držení kolečka (prostřední tlačítko) na grafu.
	let dragging = false;

	function onMouseDown(e) {
		if (e.button !== 1) return;
		e.preventDefault(); // vypnout autoscroll Windows
		dragging = true;
	}

	// Tažení sleduje celé okno, ne jen tenhle graf: ruka nejede rovně
	// a v sadě grafů pod sebou by hned vyjela na sousední.
	function tahni(e) {
		if (!u) return;
		// Pustit kolečko jde i mimo okno, mouseup pak nepřijde.
		if (!(e.buttons & 4)) {
			dragging = false;
			return;
		}
		const secPerPx = osaO.span / Math.max(u.over.clientWidth, 1);
		pendingPan -= e.movementX * secPerPx;
		scheduleFlush();
	}

	// Marker pod kurzorem: šipka dole je terč zhruba 9 px na každou
	// stranu. Hledá se nejbližší, ne první — při přiblížení jich vedle
	// sebe může být víc.
	function markerAt(clientX, clientY) {
		if (!u || !markers.length) return null;
		const rect = u.over.getBoundingClientRect();
		const x = clientX - rect.left;
		const y = clientY - rect.top;
		// Terč je spodní třetina grafu, kde šipka sedí.
		if (y < rect.height - 22) return null;
		let best = null;
		let bestD = 10;
		for (const m of markers) {
			const mx = u.valToPos(m.ts, 'x', false);
			const d = Math.abs(mx - x);
			if (d < bestD) {
				bestD = d;
				best = m;
			}
		}
		return best;
	}

	function onClick(e) {
		if (!u) return;
		// Klik na šipku incidentu je odkaz, ne zámek na bod v čase.
		const m = markerAt(e.clientX, e.clientY);
		if (m) {
			onmarker(m);
			return;
		}
		// Čas z pozice kliknutí (ne z cursor.idx — ten může být po
		// aktualizaci dat zastaralý).
		const rect = u.over.getBoundingClientRect();
		const t = u.posToVal(e.clientX - rect.left, 'x');
		if (sloupce) {
			const s = sloupecV(t);
			onpin((s.od + s.do) / 2, s);
			return;
		}
		const i = nearestIdx(t);
		if (i != null && ts[i] != null) {
			onpin(ts[i]);
		}
	}

	// Tažení spodní čáry (pan indikátoru) — grab & scroll historií.
	let trackEl = $state();
	// $state, protože se podle něj v šabloně schovává pan indikátor —
	// jako obyčejná proměnná se změna při tažení nikam nepromítla.
	let trackDrag = $state(false);

	function trackSeek(clientX) {
		const last = lastTs();
		if (!trackEl || last == null) return;
		const rect = trackEl.getBoundingClientRect();
		const frac = Math.min(1, Math.max(0, (clientX - rect.left) / rect.width));
		// frac = střed okna v hodinové historii
		const histStart = last - SPAN_MAX;
		setEnd(histStart + frac * SPAN_MAX + osaO.span / 2);
		scheduleFlush();
	}

	function onTrackDown(e) {
		trackDrag = true;
		trackSeek(e.clientX);
	}
	function onWinMove(e) {
		if (trackDrag) trackSeek(e.clientX);
		if (dragging) tahni(e);
	}
	function onWinUp() {
		trackDrag = false;
		dragging = false;
	}

	function build() {
		const faint = cssVar('--text-faint') || '#88888f';
		const grid = 'rgba(255,255,255,0.07)';
		const netDown = cssVar('--net-down') || '#7cc0ff';
		const netUp = cssVar('--net-up') || '#c4a7ff';
		const warn = cssVar('--warn') || '#f59e0b';
		const danger = cssVar('--danger') || '#ef4444';
		// Musí být hotové dřív než new uPlot — ten kreslí hned
		// (gradient zátěže, markery, tečka zámku).
		barvy = {
			ok: hexToRgb(cssVar('--ok') || '#4ade80'),
			warn: hexToRgb(warn),
			danger: hexToRgb(danger),
			warnCss: warn,
			dangerCss: danger,
			netDown,
			netUp
		};

		u?.destroy();
		// Tečky dědí barvu své křivky (u procent tedy gradient podle
		// zátěže) a zůstávají duté — stejně jako tečka pod kurzorem.
		const tecky = { show: ukazTecky, size: 5 };
		const series = sloupce
			? [{}, { paths: () => null, points: { show: false } }]
			: isNet
			? [
					{},
					{
						width: 1.6,
						stroke: netDown,
						fill: rgba(hexToRgb(netDown), 0.06),
						gaps: preruseni,
						points: tecky
					},
					{ width: 1.6, stroke: netUp, fill: rgba(hexToRgb(netUp), 0.06), gaps: preruseni, points: tecky }
				]
			: [
					{},
					{
						width: 1.8,
						stroke: (uu) => gradient(uu, 1),
						fill: (uu) => gradient(uu, isTemp ? 0.22 : 0.07),
						gaps: preruseni,
						points: tecky
					}
				];

		u = new uPlot(
			{
				width: el.clientWidth,
				height: vyska,
				padding: vSade ? [6, 10, casovaOsa ? 0 : 6, 0] : [12, 10, 0, 0],
				legend: { show: false },
				cursor: {
					show: !vSade,
					x: true,
					y: false,
					drag: { x: false, y: false },
					// Žádné tečky při hoveru — jen linka; tečka patří zámku.
					points: { show: false },
					// Dvojklik uPlotu nemá co dělat.
					//
					// uPlot si na dvojklik váže vlastní „reset zoomu":
					// odzoomoval graf na celý rozsah dat a náš
					// `applyScale()` ho hned nato vrátil zpátky. Navenek
					// to vypadalo, že graf problikne a chvíli si dělá,
					// co chce. Rozsah osy tady řídíme sami (kolečko,
					// Ctrl+kolečko, tažení), takže se ta vazba ruší.
					bind: { dblclick: () => null }
				},
				scales: {
					y: isNet
						? { range: (_u, _min, max) => [0, Math.max((max ?? 0) * 1.15, yMin)] }
						: isTemp
							? // Pevných 20–100 °C, ať jdou součástky srovnat; mimo ně se osa natáhne.
								{ range: (_u, min, max) => [Math.min(20, (min ?? 20) - 5), Math.max(100, (max ?? 100) + 5)] }
							: { range: [0, 100] }
				},
				axes: [
					{
						show: casovaOsa,
						size: 38,
						stroke: faint,
						font: '10px "Fira Mono", monospace',
						ticks: { show: false },
						grid: { show: false },
						values: CASY
					},
					{
						stroke: faint,
						font: '10px "Fira Mono", monospace',
						// V sadě musí všechny grafy začínat ve stejném místě.
						size: isNet || vSade ? 64 : 42,
						space: vSade ? 22 : 30,
						ticks: { show: false },
						grid: { stroke: grid, width: 1, dash: [2, 4] },
						values: (_u, vals) => vals.map((v) => (sloupce ? fmtObjem(v) : isNet ? fmtBps(v) : `${String(v).replace('.', ',')} ${isTemp ? '°C' : '%'}`))
					}
				],
				series,
				hooks: {
					setCursor: [
						(uu) => {
							if (sloupce) {
								const x = uu.cursor.left;
								onhover(x == null || x < 0 ? null : sloupecV(uu.posToVal(x, 'x')));
								return;
							}
							const i = uu.cursor.idx;
							if (i == null || ts[i] == null) {
								onhover(null);
							} else {
								onhover({ t: ts[i], i });
							}
						}
					],
					draw: [
						(uu) => {
							drawGaps(uu);
							if (sloupce) drawSloupce(uu);
							if (vSade) drawNula(uu);
							drawMarkers(uu);
							positionPin();
							const dpr = window.devicePixelRatio || 1;
							const levo = uu.bbox.left / dpr;
							const sirka = uu.bbox.width / dpr;
							if (osaO.levo !== levo) osaO.levo = levo;
							if (osaO.sirka !== sirka) osaO.sirka = sirka;
						}
					]
				}
			},
			chartData(),
			el
		);

		pinLineEl = document.createElement('div');
		pinLineEl.className = 'pin-line';
		pinLineEl.style.display = 'none';
		pinDotEl = document.createElement('div');
		pinDotEl.className = 'pin-dot';
		pinDotEl.style.display = 'none';
		pinLabelEl = document.createElement('div');
		pinLabelEl.className = 'pin-label';
		pinLabelEl.style.display = 'none';
		u.over.appendChild(pinLineEl);
		u.over.appendChild(pinDotEl);
		u.over.appendChild(pinLabelEl);
		u.over.addEventListener('wheel', onWheel, { passive: false });
		u.over.addEventListener('click', onClick);
		u.over.addEventListener('mousedown', onMouseDown);
		// auxclick = kliknutí kolečkem — nesmí se počítat jako zámek
		u.over.addEventListener('auxclick', (e) => e.preventDefault());
		applyScale();
	}

	onMount(() => {
		build();
		const ro = new ResizeObserver(() => {
			if (el && u) {
				u.setSize({ width: el.clientWidth, height: vyska });
				applyScale();
			}
		});
		ro.observe(el);
		return () => {
			ro.disconnect();
			u?.destroy();
		};
	});

	// POZOR na reaktivitu: těla efektů běží v untrack(), aby efekt
	// závisel JEN na vyjmenovaných hodnotách. Bez toho si build()
	// přečte i ts/values a graf se přestaví při každém ticku dat —
	// zmizí kurzor, zámek i rozjetá interakce.
	$effect(() => {
		rezim;
		untrack(() => {
			if (u && el) build();
		});
	});

	$effect(() => {
		// Závislosti: data — ale čtou se DÉLKA a POSLEDNÍ prvek, ne jen
		// odkaz na pole.
		//
		// Řady se plní na místě, takže se odkaz nemění a samotné `ts;`
		// by po prvním vykreslení nikdy víc nespustilo překreslení:
		// graf by se jednou nakreslil a pak zamrzl. Poslední prvek osy
		// je časové razítko, takže se s každým vzorkem prokazatelně
		// liší — na tom se dá závislost postavit.
		ts.length;
		ts[ts.length - 1];
		values.length;
		values2?.length;
		ted;
		// U sloupců se přepisuje i poslední kbelík, délka tedy nestačí.
		if (sloupce) values;
		untrack(() => {
			if (!u) return;
			u.setData(chartData(), false);
			applyScale();
			// Kurzor se sám přepočítává jen při pohybu myši — po posunu
			// dat pod nehybnou myší ho znovu vyhodnotíme, aby nezamrzl.
			if (u.cursor.left != null && u.cursor.left >= 0) {
				u.setCursor({ left: u.cursor.left, top: u.cursor.top });
			}
		});
	});

	$effect(() => {
		pinned;
		untrack(() => (sloupce ? u?.redraw(false) : positionPin()));
	});

	$effect(() => {
		// Osou může hýbat i jiný graf ze stejné sady.
		osaO.span;
		osaO.konec;
		untrack(applyScale);
	});

	$effect(() => {
		// závislost: markery incidentů — jen překreslení canvasu
		markers;
		untrack(() => u?.redraw(false));
	});
</script>

<div class="wrap">
	<div bind:this={el} class="chart"></div>

	{#if isNet && !vSade}
		<div class="legend label-tech">
			<span><i class="sw down"></i> {labels[0]}</span>
			<span><i class="sw up"></i> {labels[1]}</span>
		</div>
	{/if}

	<!-- Zoom indikátor: střed = odzoomováno, plná výška = přizoomováno -->
	{#if !vSade}
	<div
		class="zoom-ind"
		class:hidden={osaO.span === osaO.vychozi}
		style:height={`${50 + 50 * zoomT}%`}
	></div>
	{/if}

	<!-- Pan indikátor: pozice okna v hodinové historii (skrytý na živě);
	     jde grabnout a scrollovat tažením -->
	{#if casovaOsa}
	<!-- svelte-ignore a11y_no_static_element_interactions -->
	<div
		class="pan-ind"
		class:hidden={follow && !trackDrag}
		bind:this={trackEl}
		onmousedown={onTrackDown}
	>
		<div
			class="thumb"
			style:left={`${panFrac.left * 100}%`}
			style:width={`${Math.max(panFrac.width * 100, 2)}%`}
		></div>
	</div>
	{/if}
</div>

<svelte:window onmousemove={onWinMove} onmouseup={onWinUp} />

<style>
	.wrap {
		position: relative;
		width: 100%;
		padding-right: 10px;
	}
	.chart {
		width: 100%;
	}
	.chart :global(.u-over) {
		cursor: crosshair;
	}
	.chart :global(.pin-line) {
		position: absolute;
		top: 0;
		bottom: 0;
		width: 0;
		border-left: 1px solid rgba(255, 255, 255, 0.55);
		pointer-events: none;
	}
	/* Štítek zámku s časem — přilepený k lince. */
	.chart :global(.pin-label) {
		position: absolute;
		top: 4px;
		padding: 2px 6px;
		border: 1px solid var(--border-strong);
		border-radius: var(--radius-sm);
		background: rgba(20, 21, 26, 0.92);
		font-family: var(--font-mono);
		font-size: var(--fs-3xs);
		letter-spacing: 0.04em;
		color: var(--text);
		pointer-events: none;
		white-space: nowrap;
	}
	/* Tečka zámku — plná linka, dutý střed v barvě hodnoty. */
	.chart :global(.pin-dot) {
		position: absolute;
		width: 9px;
		height: 9px;
		border-radius: 50%;
		border: 1.6px solid var(--accent);
		background: transparent;
		transform: translate(-50%, -50%);
		pointer-events: none;
	}

	.legend {
		display: flex;
		gap: 1.2rem;
		margin-top: 0.45rem;
	}
	.legend .sw {
		display: inline-block;
		width: 14px;
		height: 2px;
		vertical-align: middle;
		margin-right: 0.35rem;
	}
	.legend .sw.down {
		background: var(--net-down);
	}
	.legend .sw.up {
		background: var(--net-up);
	}

	.zoom-ind {
		position: absolute;
		right: 2px;
		top: 50%;
		transform: translateY(-50%);
		width: 3px;
		border-radius: 2px;
		background: rgba(255, 255, 255, 0.28);
		transition: opacity 200ms ease-out, height 120ms ease-out;
	}
	.pan-ind {
		position: relative;
		height: 5px;
		margin-top: 4px;
		border-radius: 2px;
		background: rgba(255, 255, 255, 0.06);
		transition: opacity 200ms ease-out;
		cursor: grab;
	}
	.pan-ind:active {
		cursor: grabbing;
	}
	.pan-ind .thumb {
		position: absolute;
		top: 0;
		bottom: 0;
		border-radius: 2px;
		background: rgba(255, 255, 255, 0.28);
		pointer-events: none;
	}
	.hidden {
		opacity: 0;
		pointer-events: none;
	}
</style>
