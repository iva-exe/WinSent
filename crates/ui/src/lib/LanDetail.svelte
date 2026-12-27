<script>
	// Lokální síť → panel vybraného zařízení. Všechno jen ke čtení:
	// Winsent se zařízení ptá, nic na něm nenastavuje.
	import { untrack } from 'svelte';
	import { goto } from '$app/navigation';
	import { invoke } from '@tauri-apps/api/core';
	import {
		ArrowLeft,
		ArrowRight,
		ExternalLink,
		Eye,
		EyeOff,
		Globe,
		LoaderCircle,
		Pencil,
		Power,
		Trash2,
		TriangleAlert
	} from 'lucide-svelte';
	import LanIkona from '$lib/LanIkona.svelte';
	import LanGraf from '$lib/LanGraf.svelte';
	import LanCesta from '$lib/LanCesta.svelte';
	import { posuvne } from '$lib/posuvne.js';
	import { cislo, fmtLinka, fmtObjem } from '$lib/barvy.js';
	import { naInternetu } from '$lib/mapa.js';
	import { sluzbaZarizeni, NESIFROVANE } from '$lib/porty.js';
	import { DRUHY, POZNANO, coToMuzeByt, jmenoZarizeni, kPoznani, pred, stejnaKarta } from '$lib/lan.js';

	let {
		z,
		sit,
		zarizeni,
		provoz,
		doma,
		brana,
		ted,
		ikony,
		bezIkony,
		nacti,
		onaplikace,
		onmapa,
		psat = false,
		onpoznat,
		onzpet,
		onvyber,
		onupravit,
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
	const ms = (v) => (v == null ? '—' : cislo(v, v < 10 ? 1 : 0)) + ' ms';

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
	let smerSelhal = $state(false);
	let smerPokus = $state(0);
	let ukazIp = $state(false);
	$effect(() => {
		id;
		smerPokus;
		smer = null;
		smerSelhal = false;
		ukazIp = false;
		if (!smerovac) return;
		let zije = true;
		invoke('lan_smerovac', { ip, vse: true })
			.then((r) => zije && (smer = r))
			.catch(() => zije && (smerSelhal = true));
		return () => (zije = false);
	});
	const doba = (s) => (s >= 86400 ? `${Math.floor(s / 86400)} d ${Math.floor((s % 86400) / 3600)} h` : `${Math.floor(s / 3600)} h ${Math.floor((s % 3600) / 60)} min`);
	const komu = (adresa) => {
		const c = zarizeni.find((x) => x.ip === adresa || x.dalsi_ip?.includes(adresa));
		return c ? jmenoZarizeni(c) : adresa;
	};

	// ── vlastní jméno, druh a poznámka; jen v tomhle počítači ──
	let pise = $state(false);
	let nove = $state({ vlastni: '', druhVlastni: '', poznamka: '' });
	// Zapomenutí smaže i to, co si uživatel napsal; pak se ptá podruhé.
	const maPopis = $derived(!!(z.vlastni || z.druhVlastni || z.poznamka));
	let opravdu = $state(false);
	$effect(() => {
		id;
		opravdu = false;
		untrack(() => (psat ? uprav() : (pise = false)));
	});
	function zapomen() {
		if (maPopis && !opravdu) opravdu = true;
		else onzapomen();
	}
	function uprav() {
		nove = { vlastni: z.vlastni, druhVlastni: z.druhVlastni, poznamka: z.poznamka };
		pise = true;
	}
	function uloz(e) {
		e.preventDefault();
		onupravit({ ...nove, vlastni: nove.vlastni.trim(), poznamka: nove.poznamka.trim() });
		pise = false;
	}
	const NABIDKA = [['', 'Poznat samo'], ...Object.entries(DRUHY).filter(([d]) => d !== 'internet' && d !== 'nezname')];
	// Záložka drží i při přechodu na jiné zařízení, když ji to má taky.
	let zalozka = $state('prehled');
	const sluzeb = $derived(new Set([...z.sluzby?.map((s) => s.port || s.nazev) ?? [], ...(otevrene ?? [])]).size);
	const zalozky = $derived(
		z.ja || jeInternet
			? []
			: [
					['prehled', 'Přehled'],
					z.smerovac && ['internet', 'Internet'],
					['provoz', 'Provoz'],
					(online || sluzeb > 0) && ['sluzby', 'Služby', sluzeb],
					['udaje', 'Údaje']
				].filter(Boolean)
	);
	const aktivni = $derived(zalozky.some((x) => x[0] === zalozka) ? zalozka : 'prehled');

	const datum = (t) =>
		t &&
		new Date(t * 1000).toLocaleString('cs-CZ', { day: 'numeric', month: 'numeric', year: 'numeric', hour: '2-digit', minute: '2-digit' });
	const neco = (radky) => radky.filter((r) => r[1]);
	const nejiste = $derived(kPoznani(z));
	const podobna = $derived(nejiste ? stejnaKarta(z, zarizeni) : []);
	// Stejná krabička, o které už se ví, co je.
	const vzor = $derived(podobna.find((x) => !kPoznani(x) && x.druh !== z.druh));
	const zaklad = $derived(
		neco([
			['IP adresa', z.ip, 1],
			['výrobce', z.vyrobce_hlasi || z.vyrobce],
			['model', z.model],
			['poznáno podle', !z.druhVlastni && POZNANO[z.poznano]?.[1]],
			['může to být', nejiste && coToMuzeByt(z)],
			['stejná karta', podobna.map((x) => `${jmenoZarizeni(x)} (${x.ip})`).join('\n')],
			['poprvé viděno', datum(z.prvni)],
			['poznámka', z.poznamka]
		])
	);
	const adresy = $derived(
		neco([
			['IP adresa', z.ip, 1],
			['další adresy', z.dalsi_ip?.join('\n'), 1],
			['MAC', z.mac, 1],
			['', z.nahodna_mac && 'adresa vymyšlená kvůli soukromí, výrobce z ní poznat nejde']
		])
	);
	const pristroj = $derived(
		neco([
			['výrobce karty', z.vyrobce],
			['výrobce', z.vyrobce_hlasi !== z.vyrobce && z.vyrobce_hlasi],
			['model', z.model],
			['jméno v síti', z.sitove_jmeno !== z.jmeno && z.sitove_jmeno],
			['název stránky', z.titul],
			['skupina', z.skupina],
			['poprvé viděno', datum(z.prvni)]
		])
	);
	const pripojeni = $derived(
		neco([
			['připojení', { ethernet: 'kabel', wifi: 'Wi-Fi' }[sit.druh] ?? sit.adapter],
			['adaptér', sit.popis],
			['rychlost', sit.rychlost_mbps && fmtLinka(sit.rychlost_mbps)],
			['signál', sit.signal_pct != null && `${sit.signal_pct} %`],
			['brána', sit.brana, 1],
			['DNS', sit.dns.join('\n'), 1],
			['adresu přidělil', sit.dhcp ? (sit.dhcp_server ?? 'DHCP') : 'nastavená ručně']
		])
	);
</script>

<header>
	<button class="ikona-btn" aria-label="Zpět na seznam" onclick={onzpet}><ArrowLeft size={16} /></button>
	<span class="dlazdice" class:vyp={!z.online}><LanIkona druh={z.druh} size={22} /></span>
	<div class="titul">
		<h2>
			<span>{jmenoZarizeni(z)}</span>
			{#if !z.ja && !jeInternet && !pise}
				<button class="ikona-btn" title="Jméno, druh a poznámka" aria-label="Upravit" onclick={uprav}><Pencil size={13} /></button>
			{/if}
		</h2>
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

{#snippet tabulka(radky)}
	<dl>
		{#each radky as [k, v, mono], i (i)}
			<dt>{k}</dt>
			<dd class:value-mono={mono} class:dim={!k}>{v}</dd>
		{/each}
	</dl>
{/snippet}

{#snippet dlazdice(polozky)}
	<div class="cisla">
		{#each polozky as [popis, hodnota, trida], i (i)}
			<div><span class="label-tech">{popis}</span><span class="value-mono {trida}">{hodnota}</span></div>
		{/each}
	</div>
{/snippet}

{#if zalozky.length && !pise}
	<div class="seg" use:posuvne>
		{#each zalozky as [klic, nazev, pocet] (klic)}
			<button class:active={aktivni === klic} aria-pressed={aktivni === klic} onclick={() => (zalozka = klic)}>
				{nazev}{#if pocet}<i>{pocet}</i>{/if}
			</button>
		{/each}
	</div>
{/if}

{#if pise}
	<form class="telo" onsubmit={uloz}>
		<h3 class="label-tech">// jméno</h3>
		<!-- svelte-ignore a11y_autofocus -->
		<input autofocus maxlength="60" bind:value={nove.vlastni} placeholder={jmenoZarizeni({ ...z, vlastni: '' })} />
		<h3 class="label-tech">// druh</h3>
		<div class="druhy">
			{#each NABIDKA as [d, nazev] (d)}
				<button type="button" class:on={nove.druhVlastni === d} aria-pressed={nove.druhVlastni === d} onclick={() => (nove.druhVlastni = d)}>
					<LanIkona druh={d || 'nezname'} size={16} />
					{nazev}
				</button>
			{/each}
		</div>
		<h3 class="label-tech">// poznámka</h3>
		<textarea rows="3" maxlength="500" bind:value={nove.poznamka}></textarea>
		<button class="akce hlavni">Uložit</button>
		<button type="button" class="akce" onclick={() => (pise = false)}>Zrušit</button>
	</form>
{:else}
{#key id + aktivni}
	<div class="telo">
		{#if chyba}<p class="chyba">{chyba}</p>{/if}

		{#if z.ja}
			{@render dlazdice([
				['stahuje', rychlost(provoz.rx), 'down'],
				['posílá', rychlost(provoz.tx), 'up']
			])}
			<h3 class="label-tech">// připojení</h3>
			{@render tabulka(pripojeni)}
			<h3 class="label-tech">// adresy</h3>
			{@render tabulka(adresy)}
			<button class="akce" onclick={() => goto('/connection')}><ArrowRight size={14} /> Všechno o připojení</button>
		{:else if jeInternet}
			{#if doma}
				<h3 class="label-tech" title="Součet za všechna zařízení, jak ho hlásí směrovač">// celá domácnost</h3>
				{@render dlazdice([
					['stahuje', rychlost(doma.rx), 'down'],
					['posílá', rychlost(doma.tx), 'up']
				])}
			{/if}
			<h3 class="label-tech">// tenhle počítač</h3>
			{@render dlazdice([
				['stahuje', rychlost(provoz.rx), 'down'],
				['posílá', rychlost(provoz.tx), 'up']
			])}
			{#if brana}<LanCesta ip={brana} wifi={sit.druh === 'wifi'} />{/if}
			<button class="akce" onclick={onmapa}><Globe size={14} /> Kam to vede na mapě</button>
		{:else if aktivni === 'prehled'}
			{#if online}
				{@render dlazdice([
					['stahuješ', rychlost(provoz.rx), 'down'],
					['posíláš', rychlost(provoz.tx), 'up'],
					['odezva', dobre.length ? ms(odezvy.at(-1)) : '—', '']
				])}
				{#if dobre.length}
					<svg class="odezva" viewBox="0 0 40 20" preserveAspectRatio="none" aria-hidden="true">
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
					<p class="dim value-mono male">
						odezva průměr {ms(dobre.reduce((a, b) => a + b, 0) / dobre.length)} · nejvíc {ms(Math.max(...dobre))}
						{#if odezvy.length > dobre.length}· ztraceno {odezvy.length - dobre.length} z {odezvy.length}{/if}
					</p>
				{:else}
					<p class="dim male">{odezvy.length > 2 ? 'Na ping neodpovídá, některá zařízení to dělají schválně.' : 'Odezva se měří…'}</p>
				{/if}
			{/if}
			<h3 class="label-tech">// zařízení</h3>
			{@render tabulka(zaklad)}
			{#if nejiste}
				{#if vzor}
					<button class="akce" onclick={() => onupravit({ druhVlastni: vzor.druh })}>
						<LanIkona druh={vzor.druh} size={14} /> Nejspíš totéž co {jmenoZarizeni(vzor)}: označit
					</button>
				{/if}
				{#if online}
					<button class="akce" onclick={onpoznat}><Power size={14} /> Najít vypnutím</button>
				{/if}
				<button class="akce" onclick={uprav}><Pencil size={14} /> Označit, co to je</button>
			{/if}
			{#if z.stranka && online}
				<button class="akce" onclick={otevri}><ExternalLink size={14} /> Otevřít stránku zařízení</button>
			{/if}
			{#if z.zPameti}
				<button class="akce" class:opravdu onclick={zapomen} onblur={() => (opravdu = false)}>
					<Trash2 size={14} />
					{opravdu ? 'Opravdu? Smaže se i jméno a poznámka' : 'Zapomenout zařízení'}
				</button>
			{/if}
		{:else if aktivni === 'internet'}
			{#if doma}
				<h3 class="label-tech" title="Součet za všechna zařízení, jak ho hlásí směrovač">// celá domácnost</h3>
				{@render dlazdice([
					['stahuje', rychlost(doma.rx), 'down'],
					['posílá', rychlost(doma.tx), 'up']
				])}
			{/if}
			{#if online}<LanCesta {ip} wifi={sit.druh === 'wifi'} />{/if}
			{#if smer}
				<h3 class="label-tech">// připojení</h3>
				<dl>
					{#if smer.pripojeno != null}
						<dt>stav</dt>
						<dd class:ok={smer.pripojeno} class:zle={!smer.pripojeno}>
							{smer.pripojeno ? 'připojeno' : 'odpojeno'}{smer.bezi_s ? ` · ${doba(smer.bezi_s)}` : ''}
						</dd>
					{/if}
					{#if smer.verejna_ip}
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
				{#if smer.pravidla}
					<h3 class="label-tech">// otevřeno z internetu přes UPnP</h3>
					{#each smer.pravidla as p, i (i)}
						<p class="radek" class:vyp={!p.zapnute}>
							<span class="value-mono">{p.zvenku}/{p.protokol}</span>
							<ArrowRight size={13} />
							<span class="jm">{komu(p.kam)}<span class="value-mono dim">:{p.port}</span></span>
							<span class="dim popis">{p.popis}</span>
						</p>
					{:else}
						<p class="dim">Žádný port. Ručně nastavená pravidla směrovač tudy nehlásí.</p>
					{/each}
				{/if}
			{:else}
				<p class="dim">
					{!online ? 'Směrovač neodpovídá.' : smerSelhal ? 'Směrovač stav nehlásí.' : 'Ptám se směrovače…'}
				</p>
				{#if online && smerSelhal}
					<button class="akce" onclick={() => smerPokus++}>Zkusit znovu</button>
				{/if}
			{/if}
		{:else if aktivni === 'provoz'}
			<h3 class="label-tech" title="Co si mezi sebou posílají ostatní zařízení, z tohohle počítače vidět není.">
				// mezi zařízením a tímhle počítačem
			</h3>
			{#if online}
				{@render dlazdice([
					['stahuješ', rychlost(provoz.rx), 'down'],
					['posíláš', rychlost(provoz.tx), 'up']
				])}
			{/if}
			<LanGraf adresy={[z.ip, ...(z.dalsi_ip ?? [])]} {ikony} {bezIkony} {nacti} {onaplikace} />
		{:else if aktivni === 'sluzby'}
			{#if z.sluzby.length}
				<h3 class="label-tech">// nabízí v síti</h3>
				{#each z.sluzby as s, i (i)}
					<p class="radek"><span class="jm">{s.nazev}</span>{#if s.port}<span class="value-mono dim">{s.port}</span>{/if}</p>
				{/each}
			{/if}
			<h3 class="label-tech">// otevřené porty</h3>
			{#if otevrene}
				{#each otevrene as p (p)}
					<p class="radek">
						<span class="jm">{sluzbaZarizeni(p)}</span>
						{#if NESIFROVANE.has(p)}<span class="varuj" title={NESIFROVANE.get(p)}><TriangleAlert size={12} /> nešifrované</span>{/if}
						<span class="value-mono dim">{p}</span>
					</p>
				{:else}
					<p class="dim">Žádný běžný port neodpovídá.</p>
				{/each}
			{:else if online}
				<button class="akce" disabled={zkousi} onclick={zjistiPorty} title="Zkusí se připojit na 27 běžných portů, nic na ně neposílá">
					{#if zkousi}<span class="toci"><LoaderCircle size={14} /></span> Zkouším…{:else}Zjistit otevřené porty{/if}
				</button>
			{/if}
		{:else}
			<h3 class="label-tech">// adresy</h3>
			{@render tabulka(adresy)}
			<h3 class="label-tech">// zařízení</h3>
			{@render tabulka(pristroj)}
			{#if z.hlasi?.length}
				<h3 class="label-tech">// všechno, co o sobě hlásí</h3>
				<dl class="hlasi value-mono">
					{#each z.hlasi as [sluzba, k, v], i (i)}
						{#if sluzba !== z.hlasi[i - 1]?.[0]}<dt class="skupina">{sluzba}</dt>{/if}
						<dt>{k}</dt>
						<dd>{v}</dd>
					{/each}
				</dl>
			{/if}
		{/if}
	</div>
{/key}
{/if}

<style>
	header {
		display: flex;
		align-items: center;
		gap: 10px;
		margin: 0 14px 12px 0;
	}
	.telo {
		flex: 1;
		min-height: 0;
		overflow-y: auto;
		padding: 0 14px 14px 0;
	}
	.telo > h3:first-child {
		margin-top: 2px;
	}
	/* Přes celou šířku panelu; pět záložek se musí vejít vedle sebe. */
	.seg {
		margin: 0 14px 12px 0;
	}
	.seg button {
		flex: 1;
		justify-content: center;
		padding-inline: 6px;
		white-space: nowrap;
	}
	.cisla {
		display: flex;
		gap: 8px;
	}
	.cisla div {
		display: flex;
		flex: 1;
		flex-direction: column;
		gap: 2px;
		min-width: 0;
		padding: 7px 10px;
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		white-space: nowrap;
	}
	.cisla + :global(.lan-graf) {
		margin-top: 12px;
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
	.druhy {
		display: grid;
		grid-template-columns: repeat(2, minmax(0, 1fr));
		gap: 4px;
	}
	.druhy button {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 5px 9px;
		border: 1px solid transparent;
		border-radius: var(--radius-sm);
		background: none;
		color: var(--text-dim);
		font: inherit;
		font-size: var(--fs-sm);
		text-align: left;
		cursor: pointer;
	}
	.druhy button:hover {
		background: var(--surface-hover);
		color: var(--text);
	}
	.druhy button.on {
		border-color: var(--border-strong);
		background: var(--surface-hover);
		color: var(--text);
	}
	.akce.hlavni {
		border-color: rgba(255, 255, 255, 0.55);
	}
	input,
	textarea {
		box-sizing: border-box;
		width: 100%;
		resize: vertical;
		padding: 5px 9px;
		border: 1px solid var(--border-strong);
		border-radius: var(--radius-sm);
		background: var(--surface);
		color: var(--text);
		font: inherit;
		outline: none;
	}
	input:focus,
	textarea:focus {
		border-color: var(--text-dim);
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
	.popis {
		max-width: 45%;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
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
		display: block;
		width: 100%;
		height: 34px;
		margin-top: 10px;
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
	.akce.opravdu {
		border-color: var(--danger);
		color: var(--danger);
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
	.hlasi {
		font-size: var(--fs-2xs);
	}
	.skupina {
		grid-column: 1 / -1;
		margin-top: 6px;
		color: var(--text);
	}
</style>
