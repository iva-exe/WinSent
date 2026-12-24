<script>
	// Ikona druhu zařízení v Lokální síti.
	import {
		Cloud,
		Router,
		Wifi,
		Monitor,
		Laptop,
		Smartphone,
		Tablet,
		Tv,
		Speaker,
		Printer,
		HardDrive,
		Cctv,
		Gamepad2,
		Lightbulb,
		CircleQuestionMark
	} from 'lucide-svelte';

	let { druh, size = 18 } = $props();
	const IKONY = {
		internet: Cloud,
		router: Router,
		ap: Wifi,
		pocitac: Monitor,
		notebook: Laptop,
		telefon: Smartphone,
		tablet: Tablet,
		tv: Tv,
		repro: Speaker,
		tiskarna: Printer,
		nas: HardDrive,
		kamera: Cctv,
		konzole: Gamepad2,
		domacnost: Lightbulb
	};
	const Ikona = $derived(IKONY[druh] ?? CircleQuestionMark);
</script>

<Ikona {size} strokeWidth={1.6} />
