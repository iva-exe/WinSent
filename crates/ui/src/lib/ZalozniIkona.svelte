<script module>
	// Jména záložních ikon (lib/ikonyzaloha.js) → komponenty lucide.
	// Jména jsou česká a obecná („stit", ne „ShieldCheck"), ať mapa
	// procesů nezávisí na tom, jak se ikona v lucide zrovna jmenuje.
	import {
		Activity,
		AudioLines,
		Box,
		Boxes,
		Bug,
		CalendarClock,
		Component,
		Cpu,
		Database,
		File,
		Folder,
		Gamepad2,
		HardDrive,
		KeyRound,
		Keyboard,
		Layers,
		LayoutGrid,
		Lock,
		MemoryStick,
		MonitorCog,
		Network,
		Package,
		PanelsTopLeft,
		Plug,
		Printer,
		RefreshCw,
		Search,
		Server,
		Settings,
		Shield,
		ShieldCheck,
		SquareTerminal,
		Type,
		User,
		Wifi,
		Cog,
		Microchip
	} from 'lucide-svelte';

	export const IKONY = {
		aktivita: Activity,
		aktualizace: RefreshCw,
		balik: Package,
		boxy: Boxes,
		chyba: Bug,
		cip: Microchip,
		cpu: Cpu,
		database: Database,
		disk: HardDrive,
		hledat: Search,
		hra: Gamepad2,
		kalendar: CalendarClock,
		klavesnice: Keyboard,
		klic: KeyRound,
		komponenta: Component,
		krabice: Box,
		memory: MemoryStick,
		monitor: MonitorCog,
		mrizka: LayoutGrid,
		nastaveni: Settings,
		panely: PanelsTopLeft,
		pismo: Type,
		server: Server,
		shield: Shield,
		sit: Network,
		slozka: Folder,
		sluzba: Cog,
		soubor: File,
		stit: ShieldCheck,
		terminal: SquareTerminal,
		tisk: Printer,
		uzivatel: User,
		vrstvy: Layers,
		wifi: Wifi,
		zamek: Lock,
		zasuvka: Plug,
		zvuk: AudioLines
	};
</script>

<script>
	// Záložní ikona v rámečku stejné velikosti jako ikona aplikace — řádky
	// s ní i bez ní lícují. Neznámé jméno = krabička, nikdy prázdno.
	// `mezera` = odstup vpravo, když stojí přímo před textem (jako SymIkona).
	let { jmeno = 'krabice', size = 18, title = undefined, mezera = false } = $props();
	let Ikona = $derived(IKONY[jmeno] ?? Box);
</script>

<span class="zi" class:mezera style:width="{size}px" style:height="{size}px" {title} aria-hidden="true">
	<Ikona size={Math.max(10, Math.round(size * 0.78))} strokeWidth={1.75} />
</span>

<style>
	.zi {
		flex: none;
		display: inline-grid;
		place-items: center;
		border-radius: 3px;
		color: var(--text-dim);
		vertical-align: middle;
	}
	.mezera {
		margin-right: 6px;
	}
</style>
