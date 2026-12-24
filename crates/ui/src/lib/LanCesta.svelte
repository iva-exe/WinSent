<script>
	// Lokální síť → internet: odezva po cestě ven vedle sebe, aby bylo
	// vidět, jestli to vázne doma, u poskytovatele, nebo až dál.
	// Měří se jen s otevřeným panelem.
	import { invoke } from '@tauri-apps/api/core';
	import { cislo } from '$lib/barvy.js';
	import { kdeVazne } from '$lib/lan.js';

	let { ip, wifi } = $props();

	const NEJVIC = 40;
	let mereni = $state.raw([]);
	$effect(() => {
		const adresa = ip;
		let zije = true;
		let bezi = false;
		mereni = [];
		const zmer = async () => {
			if (document.hidden || bezi) return;
			bezi = true;
			try {
				const c = await invoke('lan_cesta', { ip: adresa });
				if (zije) mereni = [...mereni.slice(1 - NEJVIC), c];
			} catch {
				/* směrovač mezitím zmizel */
			}
			bezi = false;
		};
		zmer();
		const t = setInterval(zmer, 2000);
		return () => {
			zije = false;
			clearInterval(t);
		};
	});

	const posledni = $derived(mereni.at(-1));
	const radky = $derived(
		[
			['smerovac', 'směrovač', null],
			['poskytovatel', 'poskytovatel', 'První stroj za tvojí sítí. Na ping odpovídat nemusí.'],
			['internet', 'internet', 'Prázdný ping na veřejný server 1.1.1.1 (Cloudflare), když mlčí, na 9.9.9.9 (Quad9).']
		].filter(([k]) => k !== 'poskytovatel' || posledni?.poskytovatel_znam)
	);
	const nejvic = $derived(Math.max(20, ...mereni.flatMap((m) => [m.smerovac, m.poskytovatel, m.internet].map((v) => v ?? 0))));
	const zaver = $derived(kdeVazne(mereni, wifi));
	const ms = (v) => (v == null ? 'ztraceno' : cislo(v, v < 10 ? 1 : 0) + ' ms');
</script>

<h3 class="label-tech">// kde to vázne</h3>
<p class="zaver {zaver[0]}">{zaver[1]}</p>
{#each radky as [klic, nazev, popis] (klic)}
	<div class="usek" title={popis}>
		<span class="nazev">{nazev}</span>
		<svg viewBox="0 0 {NEJVIC} 20" preserveAspectRatio="none" aria-hidden="true">
			{#each mereni as m, i (i)}
				{@const v = m[klic]}
				{@const h = v == null ? 20 : Math.max(1, (v / nejvic) * 20)}
				<rect x={NEJVIC - mereni.length + i + 0.12} width="0.76" y={20 - h} height={h} class:ztrata={v == null} />
			{/each}
		</svg>
		<span class="value-mono" class:zle={posledni && posledni[klic] == null}>{posledni ? ms(posledni[klic]) : '—'}</span>
	</div>
{/each}

<style>
	h3 {
		margin: 16px 0 6px;
		font-weight: 500;
	}
	.zaver {
		margin: 0 0 6px;
		font-size: var(--fs-sm);
		color: var(--text-dim);
	}
	.zaver.ok {
		color: var(--ok);
	}
	.zaver.vazne {
		color: var(--warn);
	}
	.usek {
		display: grid;
		grid-template-columns: 92px minmax(0, 1fr) 72px;
		align-items: center;
		gap: 10px;
		padding: 3px 0;
		font-size: var(--fs-sm);
	}
	.nazev {
		color: var(--text-dim);
	}
	svg {
		width: 100%;
		height: 22px;
	}
	rect {
		fill: rgba(255, 255, 255, 0.55);
	}
	rect.ztrata {
		fill: var(--danger);
		opacity: 0.45;
	}
	.value-mono {
		font-size: var(--fs-xs);
		text-align: right;
	}
	.zle {
		color: var(--danger);
	}
</style>
