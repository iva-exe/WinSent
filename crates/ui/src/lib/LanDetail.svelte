<script>
	// Lokální síť → panel vybraného zařízení. Všechno jen ke čtení:
	// Winsent se zařízení ptá, nic na něm nenastavuje.
	import { goto } from '$app/navigation';
	import { invoke } from '@tauri-apps/api/core';
	import {
		ArrowLeft,
		ArrowRight,
		ChevronRight,
		ExternalLink,
		Eye,
		EyeOff,
		Globe,
		LoaderCircle,
		Pencil,
		Trash2,
		TriangleAlert
	} from 'lucide-svelte';
	import LanIkona from '$lib/LanIkona.svelte';
	import LanGraf from '$lib/LanGraf.svelte';
	import { rozbal } from '$lib/rozbal.js';
	import { fmtObjem } from '$lib/barvy.js';
	import { naInternetu } from '$lib/mapa.js';
	import { sluzbaZarizeni, NESIFROVANE } from '$lib/porty.js';
	import { DRUHY, jmenoZarizeni, pred } from '$lib/lan.js';

	let {
		z,
		sit,
		zarizeni,
		provoz,
		doma,
		ted,
		ikony,
		bezIkony,
		nacti,
		onaplikace,
		onmapa,
		onzpet,
		onvyber,
		onjmeno,
		onzapomen
	} = $props();

	const rychlost = (b) => (b >= 1 ? fmtObjem(b) + '/s' : '—');
	const id = $derived(z.id);
	const ip = $derived(z.ip);
	const online = $derived(z.online);
	const jeInternet = $derived(z.druh === 'internet');
	// Zařízení přichází s každým načtením v novém objektu. Co spouští
	// měření, jde přes odvozené hodnoty, jinak by pořád začínalo znovu.
	const merit = $derived(!z.ja && !jeInternet && online);
	const smerovac = $derived(!!z.smerovac && online);

	// ── odezva ──
	let odezvy = $state([]);
	$effect(() => {
		id;
		odezvy = [];
		if (!merit) return;
		const adresa = ip;
		let zije = true;
		let bezi = false;
		const zmer = async () => {
			if (document.hidden || bezi) return;
			bezi = true;
			try {
				const ms = await invoke('lan_odezva', { ip: adresa });
				if (zije) odezvy = [...odezvy.slice(-39), ms];
			} catch {
				/* zařízení mezitím zmizelo */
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
	const dobre = $derived(odezvy.filter((o) => o != null));
	const nejvic = $derived(Math.max(5, ...dobre));
	const ms = (v) => (v == null ? '—' : v < 10 ? v.toFixed(1).replace('.', ',') : Math.round(v)) + ' ms';

	// ── otevřené služby ──
	let zkousi = $state(false);
	let chyba = $state('');
	let porty = $state(null);
	$effect(() => {
		id;
		porty = null;
		chyba = '';
		zkousi = false;
	});
	const otevrene = $derived(porty ?? z.porty);
	async function zjistiPorty() {
		const pro = id;
		zkousi = true;
		chyba = '';
		try {
			const r = await invoke('lan_porty', { ip });
			if (pro === id) porty = r;
		} catch (e) {
			if (pro === id) chyba = String(e);
		}
		if (pro === id) zkousi = false;
	}
	const otevri = () => invoke('lan_otevrit', { ip }).catch((e) => (chyba = String(e)));

	// ── směrovač ──
	let smer = $state(null);
	let ukazIp = $state(false);
	$effect(() => {
		id;
		smer = null;
		ukazIp = false;
		if (!smerovac) return;
		let zije = true;
		invoke('lan_smerovac', { ip, vse: true })
			.then((r) => zije && (smer = r))
			.catch(() => {});
		return () => (zije = false);
	});
	const doba = (s) => (s >= 86400 ? `${Math.floor(s / 86400)} d ${Math.floor((s % 86400) / 3600)} h` : `${Math.floor(s / 3600)} h ${Math.floor((s % 3600) / 60)} min`);
	const komu = (adresa) => {
		const c = zarizeni.find((x) => x.ip === adresa || x.dalsi_ip?.includes(adresa));
		return c ? jmenoZarizeni(c) : adresa;
	};

	// ── vlastní jméno ──
	let pise = $state(false);
	let text = $state('');
	$effect(() => {
		id;
		pise = false;
	});
	function uloz() {
		if (!pise) return;
		pise = false;
		onjmeno(text.trim().slice(0, 60));
	}
	let hlasiOtevrene = $state(false);

	const udaje = $derived(
		jeInternet
			? []
			: [
					['IP adresa', z.ip],
					['další adresy', z.dalsi_ip?.join('\n')],
					['MAC', z.mac],
					['', z.nahodna_mac && 'adresa vymyšlená kvůli soukromí, výrobce z ní poznat nejde'],
					['výrobce karty', z.vyrobce],
					['výrobce', z.vyrobce_hlasi !== z.vyrobce && z.vyrobce_hlasi],
					['model', z.model],
					['jméno v síti', z.sitove_jmeno !== z.jmeno && z.sitove_jmeno],
					['skupina', z.skupina],
					...(z.ja
						? [
								['adaptér', sit.popis],
								['připojení', { ethernet: 'kabel', wifi: 'Wi-Fi' }[sit.druh] ?? sit.adapter],
								['rychlost', sit.rychlost_mbps && `${sit.rychlost_mbps} Mb/s`],
								['signál', sit.signal_pct != null && `${sit.signal_pct} %`],
								['brána', sit.brana],
								['DNS', sit.dns.join('\n')],
								['adresu přidělil', sit.dhcp ? (sit.dhcp_server ?? 'DHCP') : 'nastavená ručně']
							]
						: []),
					['poprvé viděno', z.prvni && new Date(z.prvni * 1000).toLocaleString('cs-CZ', { day: 'numeric', month: 'numeric', year: 'numeric', hour: '2-digit', minute: '2-digit' })]
				].filter((u) => u[1])
	);
</script>

<header>
	<button class="ikona-btn" aria-label="Zpět na seznam" onclick={onzpet}><ArrowLeft size={16} /></button>
	<span class="dlazdice" class:vyp={!z.online}><LanIkona druh={z.druh} size={22} /></span>
	<div class="titul">
		{#if pise}
			<!-- svelte-ignore a11y_autofocus -->
			<input
				autofocus
				bind:value={text}
				placeholder={jmenoZarizeni({ ...z, vlastni: '' })}
				onblur={uloz}
				onkeydown={(e) => {
					if (e.key === 'Enter') uloz();
					if (e.key === 'Escape') pise = false;
				}}
			/>
		{:else}
			<h2>
				<span>{jmenoZarizeni(z)}</span>
				{#if !z.ja && !jeInternet}
					<button
						class="ikona-btn"
						title="Pojmenovat (jen tady ve Winsentu)"
						aria-label="Pojmenovat"
						onclick={() => {
							text = z.vlastni;
							pise = true;
						}}><Pencil size={13} /></button
					>
				{/if}
			</h2>
		{/if}
		<p>
			{#if z.ja}Tenhle počítač
			{:else if jeInternet}Všechno mimo tvoji síť
			{:else}
				<i class="stav" class:on={z.online}></i>
				{DRUHY[z.druh]} · {z.online ? 'v síti' : z.naposledy ? `naposledy ${pred(z.naposledy, ted)}` : 'neodpovídá'}
			{/if}
			{#if z.nove}<span class="nove">nové</span>{/if}
		</p>
	</div>
</header>

{#if chyba}<p class="chyba">{chyba}</p>{/if}

{#if z.stranka && z.online}
	<button class="akce" onclick={otevri}><ExternalLink size={14} /> Otevřít stránku zařízení</button>
{/if}

{#if z.smerovac || jeInternet}
	<h3 class="label-tech">// internet</h3>
	<dl>
		{#if z.smerovac && smer?.pripojeno != null}
			<dt>stav</dt>
			<dd class:ok={smer.pripojeno} class:zle={!smer.pripojeno}>
				{smer.pripojeno ? 'připojeno' : 'odpojeno'}{smer.bezi_s ? ` · ${doba(smer.bezi_s)}` : ''}
			</dd>
		{/if}
		{#if doma}
			<dt title="Součet za všechna zařízení, jak ho hlásí směrovač">celá domácnost</dt>
			<dd class="value-mono"><span class="down">↓ {rychlost(doma.rx)}</span> <span class="up">↑ {rychlost(doma.tx)}</span></dd>
		{/if}
		{#if jeInternet}
			<dt>tenhle počítač</dt>
			<dd class="value-mono"><span class="down">↓ {rychlost(provoz.rx)}</span> <span class="up">↑ {rychlost(provoz.tx)}</span></dd>
		{/if}
		{#if smer?.verejna_ip}
			<dt>veřejná adresa</dt>
			<dd class="value-mono">
				{ukazIp ? smer.verejna_ip : '•••.•••.•••.•••'}
				<button class="ikona-btn" aria-label={ukazIp ? 'Skrýt' : 'Ukázat'} onclick={() => (ukazIp = !ukazIp)}>
					{#if ukazIp}<EyeOff size={13} />{:else}<Eye size={13} />{/if}
				</button>
			</dd>
			{#if !naInternetu(smer.verejna_ip)}
				<dt></dt>
				<dd class="dim">sdílená u poskytovatele, z internetu se na ni připojit nejde</dd>
			{/if}
		{/if}
	</dl>
	{#if smer?.pravidla}
		<h3 class="label-tech">// otevřeno z internetu přes UPnP</h3>
		{#each smer.pravidla as p, i (i)}
			<p class="radek" class:vyp={!p.zapnute}>
				<span class="value-mono">{p.zvenku}/{p.protokol}</span>
				<ArrowRight size={13} />
				<span class="jm">{komu(p.kam)}<span class="value-mono dim">:{p.port}</span></span>
				<span class="dim">{p.popis}</span>
			</p>
		{:else}
			<p class="dim">Žádný port. Ručně nastavená pravidla směrovač tudy nehlásí.</p>
		{/each}
	{/if}
	{#if jeInternet}
		<button class="akce" onclick={onmapa}><Globe size={14} /> Kam to vede na mapě</button>
	{/if}
{/if}

{#if z.ja}
	<h3 class="label-tech">// právě teď</h3>
	<p class="value-mono rychlosti">
		<span class="down">↓ {rychlost(provoz.rx)}</span>
		<span class="up">↑ {rychlost(provoz.tx)}</span>
	</p>
{:else if !jeInternet}
	<h3 class="label-tech" title="Co si mezi sebou posílají ostatní zařízení, z tohohle počítače vidět není.">
		// provoz s tímhle počítačem
	</h3>
	<p class="value-mono rychlosti">
		<span class="down">↓ {rychlost(provoz.rx)}</span>
		<span class="up">↑ {rychlost(provoz.tx)}</span>
	</p>
	<LanGraf adresy={[z.ip, ...(z.dalsi_ip ?? [])]} {ikony} {bezIkony} {nacti} {onaplikace} />
{/if}

{#if merit}
	<h3 class="label-tech">// odezva</h3>
	{#if dobre.length}
		<div class="odezva">
			<svg viewBox="0 0 40 20" preserveAspectRatio="none" aria-hidden="true">
				{#each odezvy as o, i (i)}
					<rect
						x={40 - odezvy.length + i + 0.12}
						width="0.76"
						y={o == null ? 0 : 20 - Math.max(1, (o / nejvic) * 20)}
						height={o == null ? 20 : Math.max(1, (o / nejvic) * 20)}
						class:ztrata={o == null}
					/>
				{/each}
			</svg>
			<span class="value-mono">{ms(odezvy.at(-1))}</span>
		</div>
		<p class="dim value-mono male">
			průměr {ms(dobre.reduce((a, b) => a + b, 0) / dobre.length)} · nejvíc {ms(Math.max(...dobre))}
			{#if odezvy.length > dobre.length}· ztraceno {odezvy.length - dobre.length} z {odezvy.length}{/if}
		</p>
	{:else}
		<p class="dim">{odezvy.length > 2 ? 'Na ping neodpovídá, některá zařízení to dělají schválně.' : 'Měří se…'}</p>
	{/if}

	<h3 class="label-tech">// služby</h3>
	{#each z.sluzby as s, i (i)}
		<p class="radek"><span class="jm">{s.nazev}</span>{#if s.port}<span class="value-mono dim">{s.port}</span>{/if}</p>
	{/each}
	{#if otevrene}
		{#each otevrene.filter((p) => !z.sluzby.some((s) => s.port === p)) as p (p)}
			<p class="radek">
				<span class="jm">{sluzbaZarizeni(p)}</span>
				{#if NESIFROVANE.has(p)}<span class="varuj"><TriangleAlert size={12} /> nešifrované</span>{/if}
				<span class="value-mono dim">{p}</span>
			</p>
		{:else}
			{#if !z.sluzby.length}<p class="dim">Žádný běžný port neodpovídá.</p>{/if}
		{/each}
	{:else}
		<button class="akce" disabled={zkousi} onclick={zjistiPorty} title="Zkusí se připojit na 27 běžných portů, nic na ně neposílá">
			{#if zkousi}<span class="toci"><LoaderCircle size={14} /></span> Zkouším…{:else}Zjistit otevřené porty{/if}
		</button>
	{/if}
{/if}

{#if udaje.length}
	<h3 class="label-tech">// údaje a nastavení</h3>
	<dl>
		{#each udaje as [k, v], i (i)}
			<dt>{k}</dt>
			<dd class:value-mono={['IP adresa', 'další adresy', 'MAC', 'brána', 'DNS'].includes(k)} class:dim={!k}>{v}</dd>
		{/each}
	</dl>
{/if}

{#if z.hlasi?.length}
	<button class="rozbalit label-tech" aria-expanded={hlasiOtevrene} onclick={() => (hlasiOtevrene = !hlasiOtevrene)}>
		<span class="sipka" class:dolu={hlasiOtevrene}><ChevronRight size={13} /></span> všechno, co o sobě hlásí ({z.hlasi.length})
	</button>
	{#if hlasiOtevrene}
		<div transition:rozbal>
			<dl class="hlasi value-mono">
				{#each z.hlasi as [sluzba, k, v], i (i)}
					{#if sluzba !== z.hlasi[i - 1]?.[0]}<dt class="skupina">{sluzba}</dt>{/if}
					<dt>{k}</dt>
					<dd>{v}</dd>
				{/each}
			</dl>
		</div>
	{/if}
{/if}

{#if z.ja}
	<button class="akce" onclick={() => goto('/connection')}><ArrowRight size={14} /> Všechno o připojení</button>
{:else if z.zPameti}
	<button class="akce" onclick={onzapomen}><Trash2 size={14} /> Zapomenout zařízení</button>
{/if}
{#if z.brana}
	<button class="akce" onclick={() => onvyber('internet')}><ArrowRight size={14} /> Internet</button>
{/if}

<style>
	header {
		display: flex;
		align-items: center;
		gap: 10px;
	}
	.dlazdice {
		display: grid;
		place-items: center;
		flex: none;
		width: 40px;
		height: 40px;
		border: 1px solid var(--border-strong);
		border-radius: var(--radius);
		background: var(--surface);
	}
	.vyp {
		color: var(--text-faint);
	}
	.titul {
		flex: 1;
		min-width: 0;
	}
	h2 {
		display: flex;
		align-items: center;
		gap: 4px;
		margin: 0;
		font-size: 1rem;
		font-weight: 600;
	}
	h2 span {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.titul p {
		display: flex;
		align-items: center;
		gap: 6px;
		margin: 1px 0 0;
		font-size: var(--fs-sm);
		color: var(--text-dim);
	}
	input {
		width: 100%;
		padding: 3px 7px;
		border: 1px solid var(--border-strong);
		border-radius: var(--radius-sm);
		background: var(--surface);
		color: var(--text);
		font: inherit;
		outline: none;
	}
	.stav {
		width: 7px;
		height: 7px;
		border-radius: 50%;
		background: var(--text-faint);
	}
	.stav.on {
		background: var(--ok);
	}
	.nove {
		padding: 0 6px;
		border: 1px solid var(--border-strong);
		border-radius: 999px;
		font-size: var(--fs-2xs);
		color: var(--text);
	}
	.ikona-btn {
		display: inline-grid;
		place-items: center;
		padding: 3px;
		border: 0;
		border-radius: var(--radius-sm);
		background: none;
		color: var(--text-dim);
		cursor: pointer;
	}
	.ikona-btn:hover {
		color: var(--text);
		background: var(--surface-hover);
	}
	h3 {
		margin: 16px 0 6px;
		font-weight: 500;
	}
	dl {
		display: grid;
		grid-template-columns: 112px minmax(0, 1fr);
		gap: 5px 10px;
		margin: 0;
		font-size: var(--fs-sm);
	}
	dt {
		color: var(--text-dim);
	}
	dd {
		margin: 0;
		white-space: pre-line;
		overflow-wrap: anywhere;
		user-select: text;
	}
	dd.value-mono {
		font-size: var(--fs-xs);
	}
	.dim {
		color: var(--text-dim);
	}
	p.dim {
		margin: 0;
		font-size: var(--fs-sm);
	}
	.male {
		margin-top: 4px !important;
		font-size: var(--fs-2xs) !important;
	}
	.ok {
		color: var(--ok);
	}
	.zle,
	.chyba {
		color: var(--danger);
	}
	.chyba {
		margin: 8px 0 0;
		font-size: var(--fs-sm);
	}
	.down {
		color: var(--net-down);
	}
	.up {
		color: var(--net-up);
	}
	.rychlosti {
		display: flex;
		gap: 12px;
		margin: 0 0 8px;
	}
	.radek {
		display: flex;
		align-items: center;
		gap: 8px;
		margin: 0;
		padding: 4px 0;
		border-bottom: 1px solid var(--border);
		font-size: var(--fs-sm);
	}
	.radek .value-mono {
		font-size: var(--fs-xs);
	}
	.radek .jm {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.varuj {
		display: inline-flex;
		align-items: center;
		gap: 4px;
		color: var(--warn);
		font-size: var(--fs-xs);
	}
	.odezva {
		display: flex;
		align-items: center;
		gap: 10px;
	}
	.odezva svg {
		flex: 1;
		height: 34px;
	}
	.odezva rect {
		fill: rgba(255, 255, 255, 0.55);
	}
	.odezva rect.ztrata {
		fill: var(--danger);
		opacity: 0.45;
	}
	.akce {
		display: inline-flex;
		align-items: center;
		gap: 7px;
		margin: 10px 6px 0 0;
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
	.rozbalit {
		display: flex;
		align-items: center;
		gap: 4px;
		margin: 16px 0 6px;
		padding: 0;
		border: 0;
		background: none;
		cursor: pointer;
	}
	.sipka {
		display: inline-flex;
		transition: transform 160ms ease;
	}
	.sipka.dolu {
		transform: rotate(90deg);
	}
	.hlasi {
		font-size: var(--fs-2xs);
	}
	.skupina {
		grid-column: 1 / -1;
		margin-top: 6px;
		color: var(--text);
	}
</style>
