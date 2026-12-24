<script>
	// Programs → Náhled procesů: stejná sada grafů jako Přehled v Tasks,
	// ale jen za jeden program (součet přes jeho procesy), a pod ní jeho
	// procesy — živě, nebo v čase, na který se kliklo.
	import { onMount, untrack } from 'svelte';
	import { invoke } from '@tauri-apps/api/core';
	import SadaGrafu from '$lib/SadaGrafu.svelte';
	import { Osa } from '$lib/osa.svelte.js';
	import { zatezSystemu } from '$lib/sysload.js';
	import { barvaBunky, cislo, fmtBps, fmtMem } from '$lib/barvy.js';

	const props = $props();
	// Rodič si vybranou aplikaci skládá s každým načtením znovu; odvozená
	// hodnota pustí dál jen skutečnou změnu klíče, ne každý nový objekt.
	const klic = $derived(props.klic);

	const DEN = 86400;
	const osa = new Osa();
	const prazdno = () => ({ ts: [], sys: [], cpu: [], ram: [], gpu: [], r: [], w: [] });
	let h = $state.raw(prazdno());
	let sit = $state.raw({ ts: [], rx: [], tx: [] });
	let ted = $state(Math.floor(Date.now() / 1000));
	let ramB = 0;
	let pinned = $state(null);
	let zive = $state.raw([]);
	let tehdy = $state.raw(null);
	let nacteno = $state(false);
	let chyba = $state('');
	let obal;

	const nyni = () => Math.floor(Date.now() / 1000);

	function pridej(s, b) {
		const ram = ramB ? (b.ws_bytes / ramB) * 100 : null;
		s.ts.push(b.ts);
		s.cpu.push(b.cpu_pct);
		s.ram.push(ram);
		s.gpu.push(b.gpu_pct);
		// Stejně jako sloupec Sys v Tasks: procesor a paměť aplikace.
		s.sys.push(zatezSystemu([b.cpu_pct, ram]));
		s.r.push(b.disk_r_bps);
		s.w.push(b.disk_w_bps);
	}

	async function nactiHistorii() {
		const k = klic;
		const now = nyni();
		try {
			if (!ramB) ramB = ((await invoke('query_system'))?.mem_total_mb ?? 0) * 1024 * 1024;
			const body = await invoke('query_app_history', { identityKey: k, from: now - DEN, to: now });
			if (k !== klic) return;
			const s = prazdno();
			for (const b of body) pridej(s, b);
			h = s;
			chyba = '';
		} catch (e) {
			if (k === klic) chyba = String(e);
		}
		if (k === klic) nacteno = true;
		await nactiSit(now - DEN);
	}

	// Síť má vlastní řadu po 10 s. Kbelíky bez provozu chybí; od chvíle,
	// kdy se měří, jsou to nuly, předtím „neměřeno".
	async function nactiSit(odkdy) {
		const k = klic;
		const now = nyni();
		try {
			const r = await invoke('query_net_history', { identityKey: k, from: odkdy, to: now });
			if (k !== klic) return;
			const podle = new Map(r.body.map(([t, a, b]) => [t, [a, b]]));
			const zac = Math.ceil(Math.max(odkdy, r.od || now) / 10) * 10;
			const n = sit.ts.findIndex((t) => t >= zac);
			const i = n === -1 ? sit.ts.length : n;
			const s = { ts: sit.ts.slice(0, i), rx: sit.rx.slice(0, i), tx: sit.tx.slice(0, i) };
			// Poslední kbelík se teprve plní — dělit ho deseti by vypadalo
			// jako propad, proto se bere až hotový.
			for (let t = zac; t + 10 <= now; t += 10) {
				const [a, b] = podle.get(t) ?? [0, 0];
				s.ts.push(t);
				s.rx.push(a / 10);
				s.tx.push(b / 10);
			}
			sit = s;
		} catch {
			/* graf sítě zůstane prázdný */
		}
	}

	async function vzorek() {
		if (document.hidden) return;
		const k = klic;
		try {
			const vse = await invoke('query_procs');
			if (k !== klic) return;
			const now = nyni();
			ted = now;
			zive = vse.filter((p) => p.identity_key === k);
			if (!nacteno || !zive.length || h.ts.at(-1) >= now) return;
			const gpu = zive.filter((p) => p.gpu_pct != null);
			const secti = (f) => zive.reduce((a, p) => a + (f(p) ?? 0), 0);
			pridej(h, {
				ts: now,
				cpu_pct: secti((p) => p.cpu_pct),
				ws_bytes: secti((p) => p.ws_bytes),
				gpu_pct: gpu.length ? secti((p) => p.gpu_pct) : null,
				disk_r_bps: secti((p) => p.disk_r_bps),
				disk_w_bps: secti((p) => p.disk_w_bps)
			});
			h = { ...h };
		} catch {
			/* služba mimo — graf se zastaví, historie zůstane */
		}
	}

	$effect(() => {
		klic;
		untrack(() => {
			h = prazdno();
			sit = { ts: [], rx: [], tx: [] };
			zive = [];
			pinned = null;
			nacteno = false;
			nactiHistorii();
			vzorek();
		});
	});

	// Zamčený čas: procesy programu z historie. Pomalejší odpověď na
	// starý zámek nesmí přepsat nový.
	let gen = 0;
	$effect(() => {
		const t = pinned;
		const g = ++gen;
		tehdy = null;
		if (t == null) return;
		invoke('query_procs_at', { ts: Math.round(t) })
			.then((r) => {
				if (g === gen) tehdy = (r?.rows ?? []).filter((p) => p.identity_key === klic);
			})
			.catch(() => {
				if (g === gen) tehdy = [];
			});
	});

	onMount(() => {
		const t = setInterval(vzorek, 1000);
		const t2 = setInterval(() => {
			if (document.hidden) return;
			// Historie se předtím nenačetla: zkusit ji znovu.
			if (chyba) nactiHistorii();
			else nactiSit(nyni() - 60);
		}, 5000);
		// Po probuzení okna se zmeškaný úsek dotáhne ze služby.
		const vid = () => !document.hidden && nactiHistorii();
		document.addEventListener('visibilitychange', vid);
		return () => {
			clearInterval(t);
			clearInterval(t2);
			document.removeEventListener('visibilitychange', vid);
		};
	});

	const grafy = $derived([
		{ id: 'sys', nazev: 'Systém', mode: 'sys', ts: h.ts, values: h.sys },
		{ id: 'cpu', nazev: 'CPU', mode: 'cpu', ts: h.ts, values: h.cpu },
		{ id: 'ram', nazev: 'RAM', mode: 'ram', ts: h.ts, values: h.ram },
		{ id: 'gpu', nazev: 'GPU', mode: 'gpu', ts: h.ts, values: h.gpu },
		{ id: 'disk', nazev: 'Disk', mode: 'net', ts: h.ts, values: h.r, values2: h.w, popisky: ['čtení', 'zápis'], yMin: 100 * 1024 },
		{ id: 'net', nazev: 'Síť', mode: 'net', ts: sit.ts, values: sit.rx, values2: sit.tx, yMin: 100 * 1024 }
	]);
	const radky = $derived(
		[...(pinned == null ? zive : (tehdy ?? []))].sort((a, b) => b.cpu_pct - a.cpu_pct || b.ws_bytes - a.ws_bytes)
	);
	const pct = (v) => (v == null ? '—' : `${cislo(v, 1)} %`);

	function klikMimo(e) {
		if (pinned != null && !obal?.contains(e.target)) pinned = null;
	}
</script>

<svelte:window onclick={klikMimo} />

<div bind:this={obal}>
	{#if chyba}<p class="stav-chyba">Historii programu nejde načíst: {chyba}</p>{/if}
	<SadaGrafu {grafy} {osa} {ted} {pinned} vyska={96} onpin={(t) => (pinned = t)} />

	<h3 class="label-tech">
		// procesy {pinned == null ? 'právě teď' : new Date(pinned * 1000).toLocaleTimeString('cs-CZ')} ({radky.length})
	</h3>
	{#if radky.length}
		<table>
			<thead>
				<tr><th>Proces</th><th class="c">PID</th><th class="c">CPU</th><th class="c">GPU</th><th class="c">Paměť</th><th class="c">I/O</th></tr>
			</thead>
			<tbody>
				{#each radky as p (p.pid)}
					{@const io = fmtBps((p.disk_r_bps ?? 0) + (p.disk_w_bps ?? 0))}
					<tr>
						<td>{p.name}</td>
						<td class="c value-mono dim">{p.pid}</td>
						<td class="c value-mono" style:color={barvaBunky(pct(p.cpu_pct), p.cpu_pct)}>{pct(p.cpu_pct)}</td>
						<td class="c value-mono" style:color={barvaBunky(pct(p.gpu_pct), p.gpu_pct)}>{pct(p.gpu_pct)}</td>
						<td class="c value-mono">{fmtMem(p.ws_bytes)}</td>
						<td class="c value-mono" style:color={barvaBunky(io, null)}>{io}</td>
					</tr>
				{/each}
			</tbody>
		</table>
	{:else if pinned == null || tehdy}
		<p class="dim">{pinned == null ? 'Program teď neběží.' : 'V tu chvíli program neběžel.'}</p>
	{/if}
</div>

<style>
	h3 {
		margin: 12px 0 6px;
		font-weight: 500;
	}
	.dim {
		color: var(--text-dim);
	}
	p {
		margin: 0 0 8px;
		font-size: var(--fs-md);
	}
	table {
		width: 100%;
		border-collapse: collapse;
		font-size: var(--fs-md);
	}
	th {
		text-align: left;
		font-family: var(--font-mono);
		font-size: var(--fs-2xs);
		text-transform: uppercase;
		letter-spacing: 0.06em;
		font-weight: 500;
		color: var(--text-faint);
		padding: 4px 0 4px 10px;
		border-bottom: 1px solid var(--border);
	}
	td {
		padding: 5px 0 5px 10px;
		border-bottom: 1px solid var(--border);
	}
	th:first-child,
	td:first-child {
		padding-left: 0;
	}
	.c {
		text-align: right;
		white-space: nowrap;
	}
	td.value-mono {
		font-size: var(--fs-sm);
	}
</style>
