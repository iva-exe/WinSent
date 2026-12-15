<script module>
	import {
		Folder,
		File,
		Image,
		Film,
		Music,
		FileArchive,
		FileText,
		FileSpreadsheet,
		Presentation,
		FileCode,
		Terminal,
		Box,
		Binary,
		Database
	} from 'lucide-svelte';

	// Ikona podle druhu souboru (lib/filetype.js). „Program" je krabička,
	// ne okno: okno se plete s generickou ikonou Windows, kterou nikde
	// nekreslíme — a .exe s plnou cestou dostane svoji skutečnou ikonu.
	const IKONY_TYPU = {
		obrazek: Image,
		video: Film,
		zvuk: Music,
		archiv: FileArchive,
		dokument: FileText,
		tabulka: FileSpreadsheet,
		prezentace: Presentation,
		kod: FileCode,
		skript: Terminal,
		program: Box,
		knihovna: Binary,
		databaze: Database,
		soubor: File
	};
	// Barvy jsou tlumené a je jich málo: v seznamu o padesáti řádcích
	// dělá duha šum, ne informaci. Jde jen o to, aby šel obrázek od
	// videa poznat periferním viděním.
	const BARVY_TYPU = {
		obrazek: 'var(--net-up)',
		video: 'var(--net-up)',
		zvuk: 'var(--net-down)',
		archiv: 'var(--warn)',
		tabulka: 'var(--ok)',
		prezentace: 'var(--warn)',
		kod: 'var(--net-down)',
		skript: 'var(--net-down)',
		program: 'var(--ok)',
		databaze: 'var(--net-down)'
	};
</script>

<script>
	// Ikona souboru nebo složky v seznamu: složka → spustitelný soubor
	// se skutečnou ikonou (přes AppIcon a hostitele) → ikona ze sady
	// Symbols (lib/symboly.js) → ikona druhu souboru z lucide. Nikdy
	// prázdné místo — řádky s ikonou i bez ní pak lícují.
	import AppIcon from '$lib/AppIcon.svelte';
	import SymIkona from '$lib/SymIkona.svelte';
	import { typSouboru } from '$lib/filetype.js';
	import { symbolSouboru } from '$lib/symboly.js';
	import { plnaCesta } from '$lib/ikonyzaloha.js';

	// `cesta` = plná cesta (pro skutečnou ikonu .exe), `jmeno` = jen
	// jméno souboru, když cesta není; `slozka` = je to adresář.
	let { cesta = '', jmeno = '', slozka = false, size = 16 } = $props();

	let nazev = $derived(jmeno || cesta.split(/[\\/]/).pop() || '');
	let typ = $derived(typSouboru(nazev));
	let symbol = $derived(slozka ? null : symbolSouboru(nazev));
	// Jen místní absolutní cesta bez %VAR% (plnaCesta) — jinak by hostitel
	// nic nenašel, a u UNC by se už při vykreslení výsledku hledání
	// přihlašoval k cizímu serveru.
	let exe = $derived(!slozka && typ.id === 'program' && !!plnaCesta(cesta));
	let Ikona = $derived(IKONY_TYPU[typ.id] ?? File);
</script>

{#if slozka}
	<Folder {size} color="var(--warn)" />
{:else if exe}
	<AppIcon path={cesta} name={nazev} {size} zaloha typ="krabice" />
{:else if symbol}
	<SymIkona src={symbol} {size} title={typ.popis} />
{:else}
	<Ikona {size} color={BARVY_TYPU[typ.id] ?? 'var(--text-faint)'} aria-label={typ.popis} />
{/if}
