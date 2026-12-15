<script>
	// Ikona aplikace / procesu s řetězem záloh — nikde nesmí zůstat
	// prázdný rámeček ani generické „okýnko" Windows (to zahazuje už
	// služba i hostitel, win_sys::icon::je_genericka):
	//
	//   1. systémový proces Windows (identita os:/name:) → ikona podle
	//      toho, co dělá (lib/ikonyzaloha.js); svchost pod jednou ikonou
	//      Windows by v seznamu nic neřekl,
	//   2. `src` — skutečná ikona od služby (exe, DisplayIcon, balíček),
	//   3. záloha od hostitele (`zaloha` = služba ikonu určitě nemá):
	//      logo balíčku, DisplayIcon, zástupce ve Startu, ikona značky
	//      s pojistkou podpisu / instalační složky,
	//   4. ikona typu z lucide (`typ`), u chráněného systémového procesu
	//      procesor,
	//   5. monogram s barvou z názvu — KB aktualizace, runtime knihovny,
	//      jazykové balíčky ikonu nemají nikde a monogram řádky odliší.
	import ZalozniIkona from '$lib/ZalozniIkona.svelte';
	import { ikonaProcesuProKlic, posledniIkonaProcesu } from '$lib/ikonyzaloha.js';
	import { zalohy, chciZalohu, klicZalohy } from '$lib/zalohaikon.svelte.js';

	let {
		src = null,
		name = '',
		size = 18,
		// Jméno image procesu (svchost.exe) — jen u řádku procesu.
		exe = '',
		// identity_key řádku; systémová mapa platí jen pro os:/name:.
		klic = '',
		pid = 0,
		path = '',
		aumid = '',
		zaloha = false,
		typ = ''
	} = $props();

	let systemova = $derived(exe ? ikonaProcesuProKlic(exe, klic) : null);
	let kz = $derived(
		!systemova && !src && zaloha ? klicZalohy({ pid, path, aumid, exe, klic }) : null
	);
	$effect(() => {
		if (kz) chciZalohu(kz, { pid, path, aumid, exe });
	});
	let zalozniSrc = $derived(kz ? zalohy[kz] : null);
	let lucide = $derived(typ || (exe ? posledniIkonaProcesu(klic) : null));

	let letter = $derived((name.trim()[0] ?? '?').toUpperCase());
	// Odstín z názvu — stabilní, ať se ikona při překreslení nemění.
	let hue = $derived.by(() => {
		let h = 0;
		for (const c of name) h = (h * 31 + c.charCodeAt(0)) % 360;
		return h;
	});
</script>

{#if systemova}
	<ZalozniIkona jmeno={systemova} {size} />
{:else if src || zalozniSrc}
	<img class="ai" style:width="{size}px" style:height="{size}px" src={src || zalozniSrc} alt="" />
{:else if lucide}
	<ZalozniIkona jmeno={lucide} {size} />
{:else}
	<span
		class="ai mono-fallback"
		style:width="{size}px"
		style:height="{size}px"
		style:font-size="{Math.round(size * 0.5)}px"
		style:background="hsl({hue} 22% 26%)"
		style:color="hsl({hue} 45% 78%)"
		aria-hidden="true">{letter}</span
	>
{/if}

<style>
	.ai {
		flex: none;
		border-radius: 3px;
		display: inline-grid;
		place-items: center;
		object-fit: contain;
	}
	.mono-fallback {
		font-family: var(--font-ui);
		font-weight: 600;
		line-height: 1;
		user-select: none;
	}
</style>
