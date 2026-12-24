<script>
	// Lokální síť → Rizika: co je z internetu otevřené dovnitř a která
	// zařízení posílají data nešifrovaně. Jen přehled, nic se nemění.
	import { invoke } from '@tauri-apps/api/core';
	import { ArrowRight, LoaderCircle, TriangleAlert } from 'lucide-svelte';
	import LanIkona from '$lib/LanIkona.svelte';
	import { NESIFROVANE, sluzbaZarizeni } from '$lib/porty.js';
	import { jmenoZarizeni } from '$lib/lan.js';

	// `smerovac` = adresa směrovače, který umí otevřené porty říct.
	let { zarizeni, smerovac, onvyber, onzmena } = $props();

	let pravidla = $state.raw(undefined);
	$effect(() => {
		const ip = smerovac;
		pravidla = undefined;
		if (!ip) {
			pravidla = null;
			return;
		}
		let zije = true;
		invoke('lan_smerovac', { ip, vse: true })
			.then((r) => zije && (pravidla = r.pravidla ?? null))
			.catch(() => zije && (pravidla = null));
		return () => (zije = false);
	});
	const zapnuta = $derived(pravidla?.filter((p) => p.zapnute) ?? []);
	const kdo = (ip) => zarizeni.find((z) => z.ip === ip || z.dalsi_ip?.includes(ip));

	const online = $derived(zarizeni.filter((z) => z.online && !z.ja));
	const zkontrolovana = $derived(online.filter((z) => z.porty));
	const nesifrovane = $derived(
		zarizeni
			.filter((z) => !z.ja)
			.flatMap((z) => {
				const porty = new Set([...(z.porty ?? []), ...(z.sluzby ?? []).map((s) => s.port)]);
				return [...porty].filter((p) => NESIFROVANE.has(p)).map((p) => ({ z, p }));
			})
	);

	let hotovo = $state(null);
	let zije = true;
	$effect(() => () => (zije = false));
	async function zkontroluj() {
		const fronta = online.map((z) => z.ip);
		const celkem = fronta.length;
		hotovo = 0;
		const delnik = async () => {
			while (zije && fronta.length) {
				try {
					await invoke('lan_porty', { ip: fronta.shift() });
				} catch {
					/* zařízení mezitím odešlo */
				}
				if (zije) hotovo = Math.min(celkem, hotovo + 1);
			}
		};
		await Promise.all([delnik(), delnik(), delnik()]);
		if (!zije) return;
		await onzmena();
		hotovo = null;
	}
</script>

<h3 class="label-tech"><span>// otevřeno z internetu</span>{#if zapnuta.length}<span>{zapnuta.length}</span>{/if}</h3>
{#each zapnuta as p, i (i)}
	{@const z = kdo(p.kam)}
	<button class="radek" disabled={!z} onclick={() => onvyber(z.id)}>
		<span class="varuj"><TriangleAlert size={16} /></span>
		<span class="hl">
			<span class="jm">{z ? jmenoZarizeni(z) : p.kam}</span>
			<span class="pod">{p.popis}</span>
		</span>
		<span class="value-mono port">{p.zvenku}/{p.protokol} <ArrowRight size={12} /> {p.port}</span>
	</button>
{:else}
	<p class="dim">
		{pravidla === undefined
			? 'Ptám se směrovače…'
			: pravidla
				? 'Žádný port přes UPnP. Ručně nastavená pravidla směrovač tudy nehlásí.'
				: 'Směrovač otevřené porty nehlásí.'}
	</p>
{/each}

<h3 class="label-tech"><span>// nešifrované služby</span>{#if nesifrovane.length}<span>{nesifrovane.length}</span>{/if}</h3>
{#each nesifrovane as { z, p } (z.id + p)}
	<button class="radek" class:pryc={!z.online} onclick={() => onvyber(z.id)}>
		<LanIkona druh={z.druh} size={18} />
		<span class="hl">
			<span class="jm">{jmenoZarizeni(z)}</span>
			<span class="pod">{sluzbaZarizeni(p)}: {NESIFROVANE.get(p)}</span>
		</span>
		<span class="value-mono port">{p}</span>
	</button>
{:else}
	<p class="dim">{zkontrolovana.length ? 'U zkontrolovaných zařízení žádná.' : 'Zatím nezkontrolováno.'}</p>
{/each}

<p class="dim stav">Zkontrolováno {zkontrolovana.length} z {online.length} zařízení v síti.</p>
<button
	class="akce"
	disabled={hotovo != null || !online.length}
	onclick={zkontroluj}
	title="U každého zařízení se zkusí připojit na 27 běžných portů, nic na ně neposílá"
>
	{#if hotovo != null}<span class="toci"><LoaderCircle size={14} /></span> {hotovo} z {online.length}{:else}Zkontrolovat zařízení{/if}
</button>

<style>
	h3 {
		display: flex;
		justify-content: space-between;
		margin: 16px 0 4px;
		padding: 0 8px 4px;
		border-bottom: 1px solid var(--border);
		font-weight: 500;
	}
	h3:first-of-type {
		margin-top: 4px;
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
	.radek:disabled {
		cursor: default;
	}
	.radek:hover:not(:disabled) {
		background: var(--surface-hover);
	}
	.pryc {
		color: var(--text-faint);
	}
	.varuj {
		display: inline-flex;
		color: var(--warn);
	}
	.hl {
		display: flex;
		flex: 1;
		flex-direction: column;
		min-width: 0;
	}
	.jm {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-size: var(--fs-md);
	}
	.pod {
		overflow-wrap: anywhere;
		font-size: var(--fs-2xs);
		color: var(--text-dim);
	}
	.port {
		display: inline-flex;
		align-items: center;
		gap: 4px;
		font-size: var(--fs-xs);
		white-space: nowrap;
	}
	.dim {
		margin: 6px 8px;
		font-size: var(--fs-sm);
		color: var(--text-dim);
	}
	.stav {
		margin-top: 14px;
	}
	.akce {
		display: inline-flex;
		align-items: center;
		gap: 7px;
		margin: 0 8px;
		padding: 5px 11px;
		border: 1px solid var(--border-strong);
		border-radius: var(--radius-sm);
		background: none;
		color: var(--text);
		font: inherit;
		font-size: var(--fs-sm);
		cursor: pointer;
	}
	.akce:hover:not(:disabled) {
		background: var(--surface-hover);
	}
	.akce:disabled {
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
</style>
