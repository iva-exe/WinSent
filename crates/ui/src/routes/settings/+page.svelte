<script>
	import { posuvne } from '$lib/posuvne.js';
	// Settings — v1 zatím jen dlaždice „Spotřeba nástroje“ (SPEC kap. 2.3):
	// rozpočet démona musí být pro uživatele ověřitelný, ne slibovaný.
	import { invoke } from '@tauri-apps/api/core';
	import { onMount } from 'svelte';
	import { daemon } from '$lib/daemon.svelte.js';
	import Num from '$lib/Num.svelte';
	import { prefs, setPref, prepniSekci, zapnoutVse, jeVyvojarska } from '$lib/prefs.svelte.js';
	import { SEKCE } from '$lib/sections.js';
	import { ROZPOCET } from '$lib/barvy.js';

	// Spouštění po přihlášení. Stav se čte ZE SYSTÉMU, ne z uloženého
	// nastavení: uživatel může položku vypnout ve Správci úloh a
	// přepínač by pak tvrdil něco jiného, než co se doopravdy děje.
	let autostart = $state(false);
	let autostartChyba = $state('');

	// Zvětšení rozhraní. Přibližuje se celé webview, ne jen písmo:
	// rozvržení míchá rem a pixely, takže samotná změna velikosti textu
	// by ho posunula a rámečky nechala, kde byly. Na malém notebooku
	// s poměrem 16:10 je i devadesát procent znát.
	const ZVETSENI = [
		{ v: 0.5, popis: '50 %' },
		{ v: 0.6, popis: '60 %' },
		{ v: 0.7, popis: '70 %' },
		{ v: 0.8, popis: '80 %' },
		{ v: 0.9, popis: '90 %' },
		{ v: 1.0, popis: '100 %' },
		{ v: 1.1, popis: '110 %' },
		{ v: 1.25, popis: '125 %' },
		{ v: 1.5, popis: '150 %' }
	];
	let zoom = $state(1);
	let zoomChyba = $state('');

	async function nastavZoom(z) {
		try {
			zoom = await invoke('set_ui_zoom', { zoom: z });
			zoomChyba = '';
		} catch (e) {
			zoomChyba = String(e);
		}
	}

	// Vyhledávací lišta jako celek. Stav drží hostitel v ui.json, protože
	// s ním souvisí i registrace klávesové zkratky — dvě pravdy na dvou
	// místech by se rozešly.
	let spotlight = $state(true);
	let spotlightChyba = $state('');

	async function prepniSpotlight() {
		try {
			await invoke('set_spotlight_enabled', { enabled: !spotlight });
			spotlight = !spotlight;
			spotlightChyba = '';
			// Hláška o obsazené zkratce patří k jejímu stavu u hostitele:
			// vypnutá lišta zkratku pustila, zapnutá ji právě zabrala.
			nactiChybuZkratky();
		} catch (e) {
			spotlightChyba = String(e);
			// Hostitel mohl stav uložit a selhat až při registraci
			// zkratky. Přepínač má ukázat, co je doopravdy uložené.
			try {
				spotlight = await invoke('get_spotlight_enabled');
			} catch {
				/* nechá se poslední známý stav */
			}
		}
	}

	onMount(async () => {
		try {
			autostart = await invoke('query_autostart');
		} catch (e) {
			autostartChyba = String(e);
		}
		try {
			spotlight = await invoke('get_spotlight_enabled');
		} catch {
			/* starší hostitel to neumí — bere se jako zapnutá */
		}
		try {
			prijmiMcp(await invoke('query_mcp'));
		} catch (e) {
			mcpChyba = String(e);
		}
		try {
			zoom = await invoke('query_ui_zoom');
		} catch {
			/* starší hostitel to neumí — zůstane sto procent */
		}
	});

	// Můstek pro Clauda (MCP). Appka jen drží přepínač; samotné čtení
	// spouští Claude, když se na něco zeptá.
	let mcp = $state(false);
	let mcpChyba = $state('');
	let mcpZkopirovano = $state(false);
	let mcpOtevreno = $state(false);
	let mcpDotaz = $state(false);

	function prijmiMcp(s) {
		mcp = s.enabled;
		mcpOtevreno = s.unprotected;
		mcpChyba = '';
	}

	// Vypnout ochranu jde jen přes varování, zapnout ji hned.
	async function nastavOtevreni(ano) {
		mcpDotaz = false;
		try {
			prijmiMcp(await invoke('set_mcp_unprotected', { unprotected: ano }));
		} catch (e) {
			mcpChyba = String(e);
		}
	}

	async function prepniMcp() {
		try {
			prijmiMcp(await invoke('set_mcp', { enabled: !mcp }));
			mcpZkopirovano = false;
		} catch (e) {
			mcpChyba = String(e);
		}
	}

	async function kopirujMcp() {
		try {
			await navigator.clipboard.writeText(await invoke('mcp_pokyn'));
			mcpZkopirovano = true;
			mcpChyba = '';
		} catch (e) {
			mcpChyba = String(e);
		}
	}

	async function prepniAutostart() {
		try {
			// Vrací se stav, jaký po změně opravdu platí — ne ten,
			// o který se žádalo.
			autostart = await invoke('set_autostart', { enabled: !autostart });
			autostartChyba = '';
		} catch (e) {
			autostartChyba = String(e);
		}
	}

	/// Kolik sekcí je zapnutých. V hlavičce karty, ať je na první pohled
	/// vidět, že je něco vypnuté — jinak se člověk diví, kam se sekce
	/// poděla, a hledá chybu tam, kde žádná není.
	let zapnutychSekci = $derived(
		SEKCE.filter((s) => !prefs.hiddenSections.includes(s.href)).length
	);
	// „Zapnout vše" vývojářskou sekci vynechává (jde jen přes varování),
	// takže tlačítko má smysl jen tehdy, když je vypnutá nějaká jiná.
	let lzeZapnoutVse = $derived(prefs.hiddenSections.some((h) => !jeVyvojarska(h)));

	// Sekce pro vývojáře čekající na potvrzení varování (null = žádná).
	// Zapnutí jen jedním klikem by z ní udělalo přepínač jako každý jiný,
	// a ona přitom umí v konzoli spouštět aktualizační příkazy.
	let vyvojarDotaz = $state(null);

	function klikNaSekci(sekce, zapnuta) {
		if (!zapnuta && jeVyvojarska(sekce.href)) {
			vyvojarDotaz = sekce;
			return;
		}
		prepniSekci(sekce.href, !zapnuta);
	}

	function potvrditVyvojare() {
		if (vyvojarDotaz) prepniSekci(vyvojarDotaz.href, true);
		vyvojarDotaz = null;
	}

	// Esc zavře varování stejně jako Zrušit. Posluchač jen po dobu
	// otevřeného dialogu — jinak by visel na okně i v jiných sekcích.
	$effect(() => {
		if (!vyvojarDotaz && !mcpDotaz) return;
		const esc = (e) => {
			if (e.key !== 'Escape') return;
			vyvojarDotaz = null;
			mcpDotaz = false;
		};
		window.addEventListener('keydown', esc);
		return () => window.removeEventListener('keydown', esc);
	});

	import { updater, checkUpdate, runUpdate } from '$lib/updater.svelte.js';
	import { gatherAll, reportText } from '$lib/pcreport.js';
	import { Download, ExternalLink, FolderOpen, RefreshCw, ShieldCheck } from 'lucide-svelte';
	// Kdy naposledy. Přesný čas nikoho nezajímá, „před chvílí" ano.

	// ── Záznam o celém počítači ──
	// Stejný účel i tvar jako záznam o incidentu: textový soubor, který
	// se dá poslat člověku nebo modelu. Sběr trvá — bere se stav ze všech
	// sekcí plus záznamy za posledních 24 hodin —, takže tlačítko musí
	// průběžně říkat, co zrovna dělá.
	let pcState = $state('idle'); // idle | busy | done | error
	let pcStep = $state('');
	let pcPath = $state('');

	async function downloadPcReport() {
		if (pcState === 'busy') return;
		pcState = 'busy';
		pcStep = 'začínám';
		try {
			const { letiste } = (await import('$lib/mapa-data.json')).default;
			const data = await gatherAll(invoke, (s) => (pcStep = s), {
				devtools: prefs.devtoolsPovoleno,
				letiste
			});
			const stamp = new Date().toISOString().slice(0, 19).replace(/[:T]/g, '-');
			pcStep = 'skládám soubor';
			const name = `winsent-pocitac-${stamp}.txt`;
			pcPath = await invoke('save_report', { name, text: reportText(data) });
			pcState = 'done';
			// Otevřít složku a soubor v ní označit — uživatel ho nemusí hledat.
			try {
				await invoke('open_path', { path: pcPath });
			} catch {
				/* Průzkumník se neotevřel; cesta zůstane vypsaná */
			}
			setTimeout(() => {
				if (pcState === 'done') pcState = 'idle';
			}, 12000);
		} catch (e) {
			pcStep = String(e);
			pcState = 'error';
			setTimeout(() => {
				if (pcState === 'error') pcState = 'idle';
			}, 12000);
		}
	}

	// Kdy naposledy se kontrolovalo. Kontrola běží každých 30 s, takže
	// 'před chvílí' by tam svítilo pořád — pod minutu se tiká po
	// sekundách, ať je vidět, že se opravdu něco děje.
	let ted = $state(Date.now());
	let lastCheck = $derived.by(() => {
		if (!updater.checkedAt) return 'zatím ne';
		const s = Math.max(0, Math.round((ted - updater.checkedAt) / 1000));
		if (s < 5) return 'právě teď';
		if (s < 60) return `před ${s} s`;
		const m = Math.round(s / 60);
		return m < 90 ? `před ${m} min` : `před ${Math.round(m / 60)} h`;
	});

	// Krátké bliknutí u čísel verzí, když kontrola doběhne. Bez něj
	// nešlo poznat, jestli tlačítko vůbec něco udělalo — většina
	// kontrol totiž skončí tím, že se nic nezměnilo.
	let justChecked = $state(false);
	let posledniBlik = 0;
	$effect(() => {
		const t = updater.checkedAt;
		if (!t || t === posledniBlik) return;
		posledniBlik = t;
		justChecked = true;
		const id = setTimeout(() => (justChecked = false), 1000);
		return () => clearTimeout(id);
	});

	// ── Klávesová zkratka vyhledávací lišty ──
	//
	// Snímá se skutečné zmáčknutí, ne psaní do políčka: nikdo nechce
	// hádat, jestli se píše „Ctrl", „Control", nebo „ctrl". Zápis se
	// skládá tady a hostitel ho stejně ještě ověří, než ho uloží.
	let zkratka = $state('');
	let hkSnimam = $state(false);
	let hkChyba = $state('');

	function zacniSnimat() {
		hkSnimam = true;
		hkChyba = '';
		window.addEventListener('keydown', snimej, true);
		// Alt+Tab do hry uprostřed snímání: okno by jinak zůstalo
		// v režimu, kdy spolkne první kombinaci, kterou člověk zmáčkne
		// po návratu — a uloží ji jako globální zkratku.
		window.addEventListener('blur', konecSnimani);
	}

	/// Jméno klávesy v zápisu, kterému rozumí parser hostitele, nebo
	/// null, když se z ní zkratka udělat nedá.
	///
	/// Dřív se bralo e.key, tedy znak podle rozložení. Na české
	/// klávesnici je to u horní řady „+ěščřžýáíé" a u Ctrl+Alt (AltGr)
	/// „€ \ |…", šipky chodí jako „ArrowLeft" — parser nic z toho nezná
	/// a Alt+1 se složilo do nesmyslného „Alt++". Číslice a šipky se proto
	/// berou z fyzické pozice (e.code). U písmen ne: e.code je pozice
	/// podle US, takže na QWERTZ by prohodilo Y a Z. Pro písmena platí
	/// keyCode, který ve WebView2 na Windows nese virtuální kód klávesy
	/// podle rozložení — přesně to, co pak dostane RegisterHotKey.
	function jmenoKlavesy(e) {
		const c = e.code;
		if (c === 'Space') return 'Space';
		let m = /^Digit([0-9])$/.exec(c);
		if (m) return m[1];
		m = /^Arrow(Left|Up|Right|Down)$/.exec(c);
		if (m) return m[1];
		if (/^F([1-9]|1[0-9]|2[0-4])$/.test(c)) return c;
		if (/^Key[A-Z]$/.test(c)) {
			if (e.keyCode >= 65 && e.keyCode <= 90) return String.fromCharCode(e.keyCode);
			if (/^[a-z]$/i.test(e.key)) return e.key.toUpperCase();
			return c.slice(3);
		}
		// Numerická klávesnice záměrně chybí: hostitel ji neumí
		// pojmenovat a uložit ji jako číslici z horní řady by vyrobilo
		// zkratku, která na numerické klávesnici nereaguje.
		const OSTATNI = ['Home', 'End', 'PageUp', 'PageDown', 'Insert', 'Delete', 'Enter', 'Tab', 'Backspace'];
		return OSTATNI.includes(c) ? c : null;
	}

	// Kombinace, které každý program používá na kopírování a spol.
	// RegisterHotKey by je zabral celému systému — Ctrl+C by pak všude
	// otevíral lištu místo kopírování, a to i ve hrách.
	const EDITACNI = ['Ctrl+C', 'Ctrl+V', 'Ctrl+X', 'Ctrl+Z', 'Ctrl+Y', 'Ctrl+A', 'Ctrl+S', 'Ctrl+F'];

	async function snimej(e) {
		e.preventDefault();
		e.stopPropagation();
		// Pojistka proti osiřelému posluchači: kdyby úklid někde selhal,
		// nesmí se stisk v jiné sekci uložit jako zkratka.
		if (!hkSnimam) {
			konecSnimani();
			return;
		}
		// Samotný modifikátor ještě není zkratka — čeká se na klávesu.
		if (['Control', 'Alt', 'AltGraph', 'Shift', 'Meta', 'OS'].includes(e.key)) return;
		if (e.key === 'Escape') {
			konecSnimani();
			return;
		}
		const casti = [];
		if (e.ctrlKey) casti.push('Ctrl');
		if (e.altKey) casti.push('Alt');
		if (e.shiftKey) casti.push('Shift');
		if (e.metaKey) casti.push('Win');
		if (!casti.length) {
			hkChyba = 'Zkratka bez modifikátoru by zabrala klávesu celému systému.';
			return;
		}
		const klavesa = jmenoKlavesy(e);
		if (!klavesa) {
			hkChyba = 'Tuhle klávesu jako zkratku použít nejde — zkus písmeno, číslici, F1–F24, šipku nebo mezerník.';
			return;
		}
		// Windows posílají AltGr jako Ctrl+Alt. Na české (a většině
		// evropských) klávesnic AltGr+V píše @, AltGr+Q \, AltGr+E €…
		// a globální zkratka Ctrl+Alt+V by ten znak sebrala všem
		// programům — od té chvíle by @ nešlo napsat nikde. Pozná se to
		// podle toho, že klávesa s Ctrl+Alt vydala jiný znak než sama.
		if (e.ctrlKey && e.altKey && !e.metaKey) {
			const pise = e.key === 'Dead' || (e.key.length === 1 && e.key.toUpperCase() !== klavesa);
			if (pise || e.getModifierState?.('AltGraph')) {
				hkChyba =
					e.key === 'Dead'
						? `Na tvé klávesnici AltGr+${klavesa} píše znak s diakritikou — zkratka by ho zabrala všem programům.`
						: `Na tvé klávesnici AltGr+${klavesa} píše „${e.key}" — zkratka by ho zabrala všem programům.`;
				return;
			}
		}
		casti.push(klavesa);
		const novy = casti.join('+');
		if (EDITACNI.includes(novy)) {
			hkChyba = `${novy} používají všechny programy — lišta by jim tu zkratku vzala.`;
			return;
		}
		konecSnimani();
		try {
			await invoke('set_spotlight_hotkey', { accel: novy });
			zkratka = novy;
			nactiChybuZkratky();
		} catch (err) {
			// Hostitel mohl zápis uložit a selhat až při registraci
			// (zkratku drží jiný program). Ukáže se chyba a k ní to, co
			// je doopravdy uložené — ne to, co se zmáčklo.
			hkChyba = String(err);
			invoke('get_spotlight_hotkey')
				.then((h) => (zkratka = h))
				.catch(() => {});
		}
	}

	/// Proč zkratka u hostitele právě neplatí (null = platí).
	///
	/// Bez toho se nepovedená registrace při startu UI nikde neukázala:
	/// výchozí Alt+mezerník drží PowerToys Run, Nastavení ukazovalo
	/// zkratku s popisem „vyvolá vyhledávání" a nic se nedělo.
	///
	/// Po NEúspěšné změně se volat nesmí: hostitel se vrátil ke staré
	/// zkratce, ta platí, a odpověď by smazala hlášku, proč nová neprošla.
	function nactiChybuZkratky() {
		invoke('get_spotlight_hotkey_error')
			.then((c) => (hkChyba = c ? String(c) : ''))
			.catch(() => {});
	}

	function konecSnimani() {
		hkSnimam = false;
		window.removeEventListener('keydown', snimej, true);
		window.removeEventListener('blur', konecSnimani);
	}

	// ── Kam se ukládá databáze ──
	//
	// Přesun se NEDĚJE odsud: databáze je otevřená a stěhovat ji pod
	// rukama by znamenalo přijít o rozepsaný WAL. Uloží se přání a
	// zbytek udělá start služby.
	let db = $state(null);
	let dbErr = $state('');
	let dbMsg = $state('');
	let dbBusy = $state(false);

	async function nacistDb() {
		try {
			db = await invoke('query_db_location');
			dbErr = '';
		} catch (e) {
			db = null;
			dbErr = String(e);
		}
	}

	async function vybratSlozku() {
		if (dbBusy) return;
		try {
			const dir = await invoke('pick_folder');
			if (dir) await ulozitSlozku(dir);
		} catch (e) {
			dbErr = String(e);
		}
	}

	async function ulozitSlozku(dir) {
		dbBusy = true;
		dbMsg = '';
		try {
			await invoke('set_db_dir', { dir });
			await nacistDb();
			dbMsg = dir ? 'Uloženo.' : 'Vrátí se na výchozí místo.';
		} catch (e) {
			// Služba přesun odmítne třeba klientovi, který neběží jako
			// správce. Odmítnutí chodí s technickou předponou z IPC —
			// uživatel má číst hlavně to, proč a co s tím, ne odkud to přišlo.
			dbErr = `Umístění se nezměnilo: ${String(e).replace(/^služba vrátila chybu:\s*/, '')}`;
		}
		dbBusy = false;
	}

	// Restart služby umí jen instalátor — UI běží pod běžným uživatelem
	// a na správu služeb nedosáhne. Stejnou cestou se služba zvedá i po
	// ručním zastavení, takže se nic nového nevymýšlí.
	async function restartSluzby() {
		dbBusy = true;
		try {
			await invoke('repair_service');
			dbMsg = 'Služba se restartuje — po naběhnutí se databáze přesune.';
		} catch (e) {
			dbErr = String(e);
		}
		dbBusy = false;
	}

	// ── Zdroje senzorů ──
	// Cizí open-source nástroje, ze kterých služba umí číst. Nic z toho
	// Winsent neinstaluje; tady je jen vidět, co v počítači je, jestli se
	// to opravdu používá, a kde nástroj najít. Seznam drží jen ověřené
	// otevřené projekty s bezpečným ovladačem — uzavřený software ani
	// monitory na zranitelném ovladači WinRing0 Winsent nečte.
	// Odkazy otevírá hostitel podle id ze svého seznamu — URL z UI nebere.
	const ZDROJE = [
		{
			id: 'pawnio',
			jmeno: 'PawnIO',
			proc: 'Otevřený ovladač, přes který služba čte teplotu přímo z čidla procesoru. Instaluje se zvlášť (nabídne ho i LibreHardwareMonitor); z jeho podepsaných modulů Winsent volá jen čtení.',
			zdroj: 'PawnIO',
			odkazy: [
				{ id: 'pawnio', text: 'GitHub' },
				{ id: 'pawnio-moduly', text: 'moduly · LGPL-2.1' }
			]
		}
	];
	let zdroje = $state(null);
	// Zdroj, ze kterého teplota CPU právě opravdu jde (z kaskády služby).
	let zdrojTeploty = $state(null);
	let zdrojeChyba = $state('');

	// Přítomnost PawnIO je levná (dotaz na správce služeb a registr) a ptá se
	// na ni interval. Jestli se teplota opravdu čte, prozradí jen celý
	// hardwarový přehled — ten služba při každém dotazu po 5 s skládá
	// znovu (SMBIOS, zařízení, SMART…), takže se bere jen při otevření
	// stránky, po návratu do okna a když se PawnIO objeví nebo zmizí.
	async function nactiZdroje(celkem = true) {
		if (document.hidden) return;
		const predtim = zdroje?.pawnio_installed;
		try {
			zdroje = await invoke('query_sensor_sources');
			zdrojeChyba = '';
		} catch (e) {
			zdrojeChyba = String(e);
		}
		if (!celkem && zdroje?.pawnio_installed === predtim) return;
		try {
			zdrojTeploty = (await invoke('query_hardware'))?.cpu_thermal?.temp_source ?? null;
		} catch {
			// Služba neběží — přítomnost nástrojů se ukáže i tak.
			zdrojTeploty = null;
		}
	}
	const obnovZdroje = () => nactiZdroje(false);
	const priNavratu = () => nactiZdroje(true);

	function stavZdroje(z) {
		if (!zdroje) return '—';
		const verze = zdroje.pawnio_version ? ` · ${zdroje.pawnio_version}` : '';
		if (zdrojTeploty === z.zdroj) return `používá se${verze}`;
		return zdroje.pawnio_installed ? `nainstalováno${verze}` : 'nenainstalováno';
	}

	async function otevriProjekt(id) {
		try {
			await invoke('open_project_page', { id });
		} catch (e) {
			zdrojeChyba = String(e);
		}
	}

	let usage = $state(null);
	let error = $state('');

	async function refresh() {
		try {
			usage = await invoke('query_self_usage');
			error = '';
		} catch (e) {
			usage = null;
			error = String(e);
		}
	}

	function fmtBytes(b) {
		const mb = b / (1024 * 1024);
		return mb >= 1024 ? `${(mb / 1024).toFixed(2)} GB` : `${mb.toFixed(1)} MB`;
	}

	onMount(() => {
		refresh();
		nacistDb();
		invoke('get_spotlight_hotkey')
			.then((h) => (zkratka = h))
			.catch(() => (zkratka = ''));
		nactiChybuZkratky();
		const t = setInterval(refresh, 2000);
		// Vlastní tikot pro 'naposledy zjištěno' — bez něj by text
		// zamrzl na hodnotě z posledního překreslení.
		const tik = setInterval(() => (ted = Date.now()), 1000);
		// Zdroje senzorů se mění jen instalací nebo spuštěním nástroje —
		// stačí jednou za deset sekund a po návratu do okna.
		nactiZdroje();
		const tz = setInterval(obnovZdroje, 10_000);
		document.addEventListener('visibilitychange', priNavratu);
		return () => {
			clearInterval(t);
			clearInterval(tik);
			clearInterval(tz);
			document.removeEventListener('visibilitychange', priNavratu);
			// Odchod ze stránky uprostřed snímání: posluchač visí na
			// window, které je společné celému oknu, takže by přežil
			// stránku, polykal klávesy v ostatních sekcích a první
			// Ctrl/Alt+klávesu uložil jako globální zkratku.
			konecSnimani();
		};
	});
</script>

<div class="settings">
	<!-- Nastavení je seznam, ne sada esejí.
	     Každý řádek má jméno, jednu větu proč a ovládání vpravo. Delší
	     vysvětlení, která tu byla dřív, natáhla stránku tak, že se v ní
	     nedalo najít, co vlastně jde přepnout. -->

	<section class="card">
		<header class="card-head"><span class="label-tech">// spouštění</span></header>

		<button class="row opt" role="switch" aria-checked={autostart} onclick={prepniAutostart}>
			<span class="row-main">
				<span class="row-name">Spouštět Winsent po přihlášení</span>
				<span class="row-why">
					Naskočí rovnou do oznamovací oblasti. Bez toho po restartu počítače nefunguje ani
					vyhledávací lišta na klávesovou zkratku — registruje ji až běžící aplikace.
				</span>
				{#if autostartChyba}
					<span class="row-err">{autostartChyba}</span>
				{/if}
			</span>
			<span class="sw" class:on={autostart}><span class="knob"></span></span>
		</button>

		<p class="row-why faint">
			Měření na pozadí běží jako služba Windows a startuje se systémem nezávisle na tomhle
			přepínači — historie i incidenty se sbírají, i když aplikaci nemáš otevřenou.
		</p>
	</section>

	<section class="card">
		<header class="card-head"><span class="label-tech">// zobrazení</span></header>

		<div class="row">
			<span class="row-main">
				<span class="row-name">Velikost rozhraní</span>
				<span class="row-why">
					Zmenší nebo zvětší všechno naráz — text i ovládací prvky. Na menších obrazovkách
					se pak vejde víc.
				</span>
				{#if zoomChyba}
					<span class="row-err">{zoomChyba}</span>
				{/if}
			</span>
			<span class="row-act zoomy" use:posuvne>
				{#each ZVETSENI as z (z.v)}
					<button class="zoom" class:on={Math.abs(zoom - z.v) < 0.01} onclick={() => nastavZoom(z.v)}>
						{z.popis}
					</button>
				{/each}
			</span>
		</div>

		<div class="row">
			<span class="row-main">
				<span class="row-name">Nuly v seznamu Tasks</span>
				<span class="row-why">
					Jako číslo, nebo pomlčkou — pak jsou na první pohled vidět jen procesy, které něco dělají.
				</span>
			</span>
			<span class="row-act zoomy" use:posuvne>
				<button
					class="zoom"
					class:on={!prefs.nulaJakoPomlcka}
					onclick={() => setPref('nulaJakoPomlcka', false)}>0.0 %</button
				>
				<button
					class="zoom"
					class:on={prefs.nulaJakoPomlcka}
					onclick={() => setPref('nulaJakoPomlcka', true)}>—</button
				>
			</span>
		</div>

		<button
			class="row opt"
			role="switch"
			aria-checked={prefs.showZeroByte}
			onclick={() => setPref('showZeroByte', !prefs.showZeroByte)}
		>
			<span class="row-main">
				<span class="row-name">Prázdné soubory v Disks & Files</span>
				<span class="row-why">Soubory o 0 B bývají zámky a rozdělaná stahování, ne smetí.</span>
			</span>
			<span class="sw" class:on={prefs.showZeroByte}><span class="knob"></span></span>
		</button>

		<button
			class="row opt"
			role="switch"
			aria-checked={prefs.showSystemStartup}
			onclick={() => setPref('showSystemStartup', !prefs.showSystemStartup)}
		>
			<span class="row-main">
				<span class="row-name">Startovací položky Windows</span>
				<span class="row-why">Jen k náhledu — přepnout je Winsent nedovolí.</span>
			</span>
			<span class="sw" class:on={prefs.showSystemStartup}><span class="knob"></span></span>
		</button>
	</section>

	<!-- Sekce aplikace. Kompaktní mřížka, ne seznam řádků s odstavci:
	     je jich čtrnáct a jde jen o zapnuto/vypnuto, takže vysvětlivka
	     u každé by z toho udělala stránku textu. -->
	<section class="card">
		<header class="card-head sek-head">
			<span class="label-tech">// sekce v aplikaci</span>
			<span class="sek-pocet mono">{zapnutychSekci} / {SEKCE.length}</span>
			{#if lzeZapnoutVse}
				<button class="sek-vse" onclick={zapnoutVse}>Zapnout vše</button>
			{/if}
		</header>
		<p class="sek-why">
			Vypnutá sekce jen zmizí z navigace. Nic se tím nevypíná ani nepřestane měřit a Nastavení
			zůstává po ruce vždycky.
		</p>
		<div class="sek-mriz">
			{#each SEKCE as sekce (sekce.href)}
				{@const zapnuta = !prefs.hiddenSections.includes(sekce.href)}
				<button
					class="sek"
					class:off={!zapnuta}
					role="switch"
					aria-checked={zapnuta}
					onclick={() => klikNaSekci(sekce, zapnuta)}
				>
					<sekce.icon size={17} strokeWidth={1.75} />
					<span class="sek-name">
						{sekce.label}
						{#if sekce.vyvojar}<span class="sek-dev">pro vývojáře</span>{/if}
					</span>
					<span class="sw sm" class:on={zapnuta}><span class="knob"></span></span>
				</button>
			{/each}
		</div>
	</section>

	<section class="card">
		<header class="card-head"><span class="label-tech">// vyhledávací lišta</span></header>

		<button class="row opt" role="switch" aria-checked={spotlight} onclick={prepniSpotlight}>
			<span class="row-main">
				<span class="row-name">Vyhledávací lišta</span>
				<span class="row-why">
					Okno na klávesovou zkratku kdekoli ve Windows. Vypnutá lišta uvolní i tu zkratku —
					sekce Vyhledávání v aplikaci funguje dál.
				</span>
				{#if spotlightChyba}
					<span class="row-err">{spotlightChyba}</span>
				{/if}
			</span>
			<span class="sw" class:on={spotlight}><span class="knob"></span></span>
		</button>

		<div class="row" class:vypnuto={!spotlight}>
			<span class="row-main">
				<span class="row-name">Klávesová zkratka</span>
				<span class="row-why">
					{#if hkSnimam}
						Zmáčkni novou kombinaci. Musí mít modifikátor (Alt, Ctrl, Shift, Win).
					{:else}
						Vyvolá vyhledávání kdekoli ve Windows, i když je aplikace zavřená.
					{/if}
				</span>
				<!-- Chyba zvlášť a červeně. Dřív nahradila popis šedým textem
				     a nepovedená registrace (zkratku drží jiný program) se
				     dala snadno přehlédnout — lišta pak prostě nešla vyvolat. -->
				{#if hkChyba}
					<span class="row-err">{hkChyba}</span>
				{/if}
			</span>
			<span class="row-act">
				<kbd class="hk" class:snimam={hkSnimam}>{hkSnimam ? '…' : zkratka || '—'}</kbd>
				<button class="v-btn" onclick={zacniSnimat} disabled={hkSnimam}>
					{hkSnimam ? 'čekám…' : 'Změnit'}
				</button>
			</span>
		</div>
	</section>

	<section class="card">
		<header class="card-head"><span class="label-tech">// verze a aktualizace</span></header>

		<div class="row">
			<span class="row-main">
				<span class="row-name">Verze</span>
				<span class="row-why">
					{#if updater.available}
						Nová verze je připravená. Aktualizace zavře aplikaci, přepíše soubory
						a spustí ji znovu.
					{:else if updater.error}
						Zjistit verzi se nepodařilo: {updater.error}
					{:else if updater.current}
						Máš aktuální verzi. Kontroluje se každých 30 sekund.
					{:else}
						Běží z vývojového stromu — aktualizace se tu nenabízí.
					{/if}
				</span>
			</span>
			<span class="row-act ver-vals" class:flash={justChecked}>
				<span class="value-mono ver-now">{updater.current || '—'}</span>
				{#if updater.available}
					<span class="ver-arrow">→</span>
					<span class="value-mono ver-new">{updater.latest || '—'}</span>
				{/if}
			</span>
		</div>

		<div class="row">
			<span class="row-main">
				<span class="row-name">Kontrola</span>
				<span class="row-why">
					{#if updater.checking}
						Ptám se repozitáře…
					{:else}
						Naposledy {lastCheck}.
					{/if}
				</span>
			</span>
			<span class="row-act">
				<button class="v-btn" disabled={updater.checking} onclick={checkUpdate}>
					<RefreshCw size={14} class={updater.checking ? 'pc-spin' : ''} />
					{updater.checking ? 'kontroluji…' : 'Zkontrolovat teď'}
				</button>
				{#if updater.available}
					<button class="v-btn primary" disabled={updater.busy} onclick={runUpdate}>
						{updater.busy ? 'stahuji…' : 'Aktualizovat'}
					</button>
				{/if}
			</span>
		</div>
		{#if updater.runError}
			<p class="row-err">{updater.runError}</p>
		{/if}
	</section>

	<section class="card">
		<header class="card-head"><span class="label-tech">// databáze</span></header>

		<div class="row">
			<span class="row-main">
				<span class="row-name">Umístění</span>
				<span class="row-why value-mono path">{db?.current_path ?? '—'}</span>
			</span>
			<span class="row-act">
				<button class="v-btn" disabled={dbBusy} onclick={vybratSlozku}>
					<FolderOpen size={14} /> Změnit
				</button>
				{#if db?.wanted_dir}
					<button class="v-btn" disabled={dbBusy} onclick={() => ulozitSlozku('')}>
						Výchozí
					</button>
				{/if}
			</span>
		</div>

		<div class="row">
			<span class="row-main">
				<span class="row-name">Velikost</span>
				<span class="row-why">Historie měření za posledních 30 dnů.</span>
			</span>
			<span class="row-act value-mono">
				{#if db}
					<Num value={db.bytes} format={fmtBytes} />
					<span class="row-sub">volno <Num value={db.free_bytes} format={fmtBytes} /></span>
				{:else}
					—
				{/if}
			</span>
		</div>

		{#if dbErr}
			<p class="row-err">{dbErr}</p>
		{:else if db?.move_error}
			<!-- Přesun se při startu služby nepovedl. Bez tohohle by v UI
			     donekonečna svítilo „čeká na restart" a jediné, co by
			     o problému vědělo, byl by log. -->
			<p class="row-err">Přesun se nepovedl: {db.move_error}</p>
		{:else if db?.pending}
			<!-- Databáze je otevřená, takže se stěhuje až při startu služby.
			     Říct to nahlas je důležitější než to schovat: jinak uživatel
			     uvidí starou cestu a bude si myslet, že se nic neuložilo. -->
			<div class="row">
				<span class="row-main">
					<span class="row-name">Čeká na restart služby</span>
					<span class="row-why">
						Přesun do <span class="value-mono">{db.wanted_dir}</span> proběhne, až se
						služba znovu spustí — teď je databáze otevřená.
					</span>
				</span>
				<span class="row-act">
					<button class="v-btn primary" disabled={dbBusy} onclick={restartSluzby}>
						<RefreshCw size={14} /> Restartovat službu
					</button>
				</span>
			</div>
		{:else if dbMsg}
			<p class="row-ok">{dbMsg}</p>
		{/if}
	</section>

	<section class="card">
		<header class="card-head"><span class="label-tech">// zdroje senzorů</span></header>

		{#each ZDROJE as z (z.id)}
			<div class="row">
				<span class="row-main">
					<span class="row-name">{z.jmeno}</span>
					<span class="row-why">{z.proc}</span>
				</span>
				<span class="row-act">
					<span class="value-mono zdroj-stav" class:aktivni={zdrojTeploty === z.zdroj}>
						{stavZdroje(z)}
					</span>
					{#each z.odkazy as o (o.id)}
						<button class="v-btn" onclick={() => otevriProjekt(o.id)}>
							<ExternalLink size={14} /> {o.text}
						</button>
					{/each}
				</span>
			</div>
		{/each}
		<div class="row">
			<span class="row-main">
				<span class="row-name">Symbols</span>
				<span class="row-why">Ikony souborů, jazyků a frameworků (Miguel Solorio). Přibalené SVG, zobrazují se jen jako obrázky.</span>
			</span>
			<span class="row-act">
				<span class="value-mono zdroj-stav">MIT</span>
				<button class="v-btn" onclick={() => otevriProjekt('symbols')}>
					<ExternalLink size={14} /> GitHub
				</button>
			</span>
		</div>
		<div class="row">
			<span class="row-main">
				<span class="row-name">Dashboard Icons</span>
				<span class="row-why">Ikony aplikací a her (homarr-labs) pro procesy, které vlastní ikonu nemají. Přibalené SVG, zobrazují se jen jako obrázky a jen u ověřeného programu — podle podpisu vydavatele nebo instalační složky.</span>
			</span>
			<span class="row-act">
				<span class="value-mono zdroj-stav">Apache-2.0</span>
				<button class="v-btn" onclick={() => otevriProjekt('dashboard-icons')}>
					<ExternalLink size={14} /> GitHub
				</button>
			</span>
		</div>
		<div class="row">
			<span class="row-main">
				<span class="row-name">ip-location-db</span>
				<span class="row-why">Tabulka zemí podle IP adresy (sapics) pro mapu v Network. Přibalená v aplikaci; hledá se v ní jen v počítači a adresy se nikam neposílají.</span>
			</span>
			<span class="row-act">
				<span class="value-mono zdroj-stav">PDDL</span>
				<button class="v-btn" onclick={() => otevriProjekt('ip-location-db')}>
					<ExternalLink size={14} /> GitHub
				</button>
			</span>
		</div>
		<div class="row">
			<span class="row-main">
				<span class="row-name">Natural Earth</span>
				<span class="row-why">Tvar světa na mapě v Network. Polohy měst jsou z OurAirports a databáze časových pásem tz, obojí taky volné dílo. Všechno přibalené.</span>
			</span>
			<span class="row-act">
				<span class="value-mono zdroj-stav">public domain</span>
				<button class="v-btn" onclick={() => otevriProjekt('natural-earth')}>
					<ExternalLink size={14} /> GitHub
				</button>
			</span>
		</div>
		<div class="row">
			<span class="row-main">
				<span class="row-name">IEEE Registration Authority</span>
				<span class="row-why">Oficiální registr výrobců síťových karet pro Lokální síť v Network. Přibalený v aplikaci; hledá se v něm jen v počítači a adresy zařízení se nikam neposílají.</span>
			</span>
			<span class="row-act">
				<span class="value-mono zdroj-stav">veřejný registr</span>
				<button class="v-btn" onclick={() => otevriProjekt('ieee-oui')}>
					<ExternalLink size={14} /> IEEE
				</button>
			</span>
		</div>
		{#if zdrojeChyba}
			<p class="row-err">{zdrojeChyba}</p>
		{/if}
	</section>

	<section class="card">
		<header class="card-head"><span class="label-tech">// záznam o počítači</span></header>

		<div class="row">
			<span class="row-main">
				<span class="row-name">Stáhnout záznam</span>
				<span class="row-why">
					Kompletní stav počítače a záznamy za 24 h do textového souboru — k analýze
					člověkem i modelem. Včetně přenosů, zemí serverů a (když je sekce zapnutá)
					vývojářských nástrojů.
				</span>
			</span>
			<span class="row-act">
				<button class="v-btn primary" disabled={pcState === 'busy'} onclick={downloadPcReport}>
					{#if pcState === 'busy'}
						<RefreshCw size={14} class="pc-spin" /> {pcStep}…
					{:else}
						<Download size={14} /> Stáhnout
					{/if}
				</button>
			</span>
		</div>
		<p class="row-why priv">
			<ShieldCheck size={14} />
			<span>
				Bez obsahu disku a bez jmen projektů. Jména účtů a počítače, IP adresy, e-maily
				a hesla v příkazech jsou zamaskované, jména Wi-Fi chybí úplně. Zůstávají jména
				programů, kdy počítač běžel a domény otevřených spojení. Uloží se do Stažených
				souborů a nikam se neodesílá.
			</span>
		</p>
		{#if pcState === 'done'}
			<p class="row-ok path">Uloženo: {pcPath}</p>
		{:else if pcState === 'error'}
			<p class="row-err">Nepodařilo se: {pcStep}</p>
		{/if}
	</section>

	<section class="card">
		<header class="card-head"><span class="label-tech">// claude</span></header>
		<button class="row opt" role="switch" aria-checked={mcp} onclick={prepniMcp}>
			<span class="row-main">
				<span class="row-name">Číst stav počítače v Claudovi</span>
				<span class="row-why">
					Jen čtení a jen když se Claude zeptá. Co přečte, zpracuje Anthropic. {mcpOtevreno
						? 'Ochrana osobních údajů je vypnutá.'
						: 'Jména účtů a počítače, vlastní IP adresa, soubory a hesla se skryjí.'}
				</span>
				{#if mcpChyba}<span class="row-err">{mcpChyba}</span>{/if}
			</span>
			<span class="sw" class:on={mcp}><span class="knob"></span></span>
		</button>
		{#if mcp}
			<div class="row">
				<span class="row-main">
					<span class="row-name">Připojit</span>
					<span class="row-why">Pokyn vlož Claudovi do chatu a pak ho restartuj.</span>
				</span>
				<span class="row-act">
					<button class="v-btn" onclick={kopirujMcp}>
						{mcpZkopirovano ? 'Zkopírováno' : 'Kopírovat pokyn'}
					</button>
				</span>
			</div>
			<button
				class="row opt"
				role="switch"
				aria-checked={mcpOtevreno}
				onclick={() => (mcpOtevreno ? nastavOtevreni(false) : (mcpDotaz = true))}
			>
				<span class="row-main">
					<span class="row-name">Vypnout ochranu osobních údajů</span>
					<span class="row-why">Claude uvidí úplně všechno, co ví Winsent.</span>
				</span>
				<span class="sw danger" class:on={mcpOtevreno}><span class="knob"></span></span>
			</button>
		{/if}
	</section>

	<section class="card">
		<header class="card-head"><span class="label-tech">// spotřeba nástroje</span></header>
		<p class="row-why">
			Démon se měří stejným samplerem jako každý jiný proces. Rozpočet: &lt; 0,5 % CPU,
			&lt; 50 MB RAM.
		</p>
		{#if usage}
			<div class="tiles">
				<div class="tile">
					<span class="label-tech">cpu</span>
					<span class="val value-mono" class:over={usage.cpu_pct > ROZPOCET.cpu_pct}>
						<Num value={usage.cpu_pct} decimals={2} suffix=" %" />
					</span>
				</div>
				<div class="tile">
					<span class="label-tech">ram</span>
					<span class="val value-mono" class:over={usage.ws_bytes > ROZPOCET.ws_bytes}>
						<Num value={usage.ws_bytes} format={fmtBytes} />
					</span>
				</div>
				<div class="tile">
					<span class="label-tech">databáze</span>
					<span class="val value-mono"><Num value={usage.db_bytes} format={fmtBytes} /></span>
				</div>
			</div>
		{:else}
			<p class="empty label-tech">{daemon.alive ? error || 'čekám na vzorek…' : 'služba neběží'}</p>
		{/if}
		<p class="row-why faint">
			Konfigurace: <span class="value-mono">%ProgramData%\syswatch\config.toml</span>
		</p>
	</section>

	<!-- Varování před zapnutím sekce pro vývojáře. Vypnutí se neptá —
	     tím se nic nespouští. -->
	{#if mcpDotaz}
		<div class="dlg-backdrop" role="presentation" onclick={() => (mcpDotaz = false)}>
			<div
				class="dlg"
				role="dialog"
				aria-modal="true"
				aria-labelledby="dlg-mcp"
				tabindex="-1"
				onclick={(e) => e.stopPropagation()}
				onkeydown={() => {}}
			>
				<h2 id="dlg-mcp">Vypnout ochranu osobních údajů?</h2>
				<p class="dlg-text">
					Claude pak uvidí všechno bez skrývání: jména účtů a počítače, tvou IP adresu, jména
					a cesty souborů, projekty i příkazy, ve kterých může být heslo nebo klíč. Co si přečte,
					odejde ke zpracování do Anthropic a zpátky to vzít nejde.
				</p>
				<p class="dlg-text">Platí to, dokud ochranu zase nezapneš.</p>
				<div class="dlg-actions">
					<button class="dlg-btn" onclick={() => (mcpDotaz = false)}>Zrušit</button>
					<button class="dlg-btn danger" onclick={() => nastavOtevreni(true)}>Vypnout ochranu</button>
				</div>
			</div>
		</div>
	{/if}

	{#if vyvojarDotaz}
		<div class="dlg-backdrop" role="presentation" onclick={() => (vyvojarDotaz = null)}>
			<div
				class="dlg"
				role="dialog"
				aria-modal="true"
				aria-labelledby="dlg-vyvojar"
				tabindex="-1"
				onclick={(e) => e.stopPropagation()}
				onkeydown={() => {}}
			>
				<h2 id="dlg-vyvojar">Nástroj pro vývojáře</h2>
				<p class="dlg-text">
					Sekce {vyvojarDotaz.label} ukazuje vývojářské nástroje v počítači — správce balíčků,
					Git, Javu, Rust, Node.js a podobné — s jejich verzemi, umístěním a tím, kde se
					používají. Ukáže i místní projekty se stavem gitu, globálně nainstalované knihovny
					a systémové knihovny (Visual C++, .NET, DirectX); to všechno jen čte.
				</p>
				<p class="dlg-text">
					U zastaralé verze nabídne aktualizační příkaz od výrobce nástroje. Spustí ho
					v konzoli uvnitř Winsentu, a to až když na to sám klikneš. Příkaz běží pod tvým
					účtem a mění nainstalované nástroje — zapni to, jen pokud víš, k čemu jsou.
				</p>
				<div class="dlg-actions">
					<button class="dlg-btn" onclick={() => (vyvojarDotaz = null)}>Zrušit</button>
					<button class="dlg-btn primary" onclick={potvrditVyvojare}>Zapnout</button>
				</div>
			</div>
		</div>
	{/if}
</div>

<style>
	.settings {
		display: flex;
		flex-direction: column;
		gap: 1rem;
	}
	.card {
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: var(--radius-lg);
		padding: 0.9rem 1rem;
	}
	.card-head {
		margin-bottom: 0.6rem;
	}
	/* ── Řádek nastavení ─────────────────────────────────────────
	   Jméno, jedna věta proč, ovládání vpravo. Řádky v kartě sedí
	   pod sebou a dělí je tenká linka, takže to čte jako seznam,
	   ne jako sada odstavců. */
	.row {
		display: flex;
		align-items: center;
		gap: 1rem;
		width: 100%;
		padding: 0.6rem 0;
		border: 0;
		border-top: 1px solid var(--border);
		background: none;
		color: var(--text);
		font: inherit;
		text-align: left;
	}
	.row:first-of-type {
		border-top: 0;
		padding-top: 0.1rem;
	}
	.row-main {
		display: flex;
		flex-direction: column;
		gap: 0.12rem;
		min-width: 0;
		flex: 1;
	}
	.row-name {
		font-size: var(--fs-lg);
		line-height: 1.3;
	}
	.row-why {
		font-size: var(--fs-sm);
		color: var(--text-dim);
		line-height: 1.4;
		margin: 0;
	}
	.row-act {
		display: flex;
		align-items: center;
		gap: 0.4rem;
		flex: none;
		white-space: nowrap;
	}
	.row-sub {
		font-size: var(--fs-xs);
		color: var(--text-faint);
		margin-left: 0.4rem;
	}
	.row-err {
		margin: 0.5rem 0 0;
		font-size: var(--fs-sm);
		color: var(--danger);
		overflow-wrap: anywhere;
	}
	.row-ok {
		margin: 0.5rem 0 0;
		font-size: var(--fs-sm);
		color: var(--ok);
		overflow-wrap: anywhere;
	}
	/* Cesta se smí zalomit kdekoli — jinak roztáhne celou kartu. */
	.path {
		overflow-wrap: anywhere;
	}
	.priv {
		display: flex;
		align-items: flex-start;
		gap: 0.45rem;
		margin-top: 0.6rem;
	}
	.faint {
		margin-top: 0.7rem;
		color: var(--text-faint);
	}
	/* Přepínatelný řádek je celý tlačítko — mířit na malý obdélníček
	   je zbytečná práce navíc. */
	.opt {
		cursor: pointer;
	}
	/* Tvar stejný jako ostatní přepínače v aplikaci — jeden jazyk. */
	/* Devět kroků se na úzkém okně na řádek nevejde — ať se zalomí
	   a drží se vpravo, jako ostatní ovládání v seznamu. */
	.zoomy {
		gap: 4px;
		flex-wrap: wrap;
		justify-content: flex-end;
		max-width: 60%;
	}
	.zoom {
		padding: 3px 8px;
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		background: var(--surface);
		color: var(--text-dim);
		font: inherit;
		font-size: var(--fs-sm);
		font-variant-numeric: tabular-nums;
		cursor: pointer;
		transition:
			color 0.12s ease,
			background 0.12s ease,
			box-shadow 0.12s ease;
	}
	.zoom:hover {
		color: var(--text);
	}
	.zoom.on {
		color: var(--text);
		background: var(--surface-hover);
		box-shadow: inset 0 0 0 1px var(--border-strong);
	}
	/* Zkratka se dá pořád nastavit, ale když je lišta vypnutá, nemá co
	   dělat — ztlumí se, aby bylo vidět, že na ní teď nezáleží. */
	.row.vypnuto {
		opacity: 0.45;
	}

	/* ── Sekce aplikace ──────────────────────────────────────────
	   Mřížka, ne sloupec: čtrnáct řádků pod sebou by z karty udělalo
	   nejdelší část Nastavení, přitom jde u každé jen o jeden přepínač. */
	.sek-head {
		display: flex;
		align-items: center;
		gap: 0.6rem;
	}
	.sek-pocet {
		font-size: var(--fs-2xs);
		color: var(--text-faint);
		font-variant-numeric: tabular-nums;
	}
	.sek-vse {
		margin-left: auto;
		padding: 2px 9px;
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		background: none;
		color: var(--text-dim);
		font: inherit;
		font-size: var(--fs-xs);
		cursor: pointer;
	}
	.sek-vse:hover {
		background: var(--surface-hover);
		color: var(--text);
	}
	.sek-why {
		margin: 0 0 0.7rem;
		font-size: var(--fs-sm);
		color: var(--text-dim);
		line-height: 1.4;
	}
	/* Jeden sloupec, ne mřížka. Vedle sebe se sekce hůř čtou: oko musí
	   skákat mezi sloupci a přepínače nejsou v jedné ose. */
	.sek-mriz {
		display: flex;
		flex-direction: column;
	}
	.sek {
		display: flex;
		align-items: center;
		gap: 0.55rem;
		width: 100%;
		padding: 0.36rem 0.1rem;
		border: 0;
		background: none;
		color: var(--text);
		font: inherit;
		font-size: var(--fs-md);
		text-align: left;
		cursor: pointer;
		border-radius: var(--radius-sm);
	}
	.sek + .sek {
		border-top: 1px solid var(--border);
	}
	.sek:hover {
		background: var(--surface-hover);
	}
	/* Vypnutá sekce zůstane čitelná, jen ustoupí — přeškrtnutí ani
	   zmizení by z přehledu udělalo hádanku. */
	.sek.off {
		color: var(--text-faint);
	}
	.sek.off :global(svg) {
		opacity: 0.55;
	}
	.sek-name {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	/* Štítek u sekce, která se zapíná přes varování. Tlumeně: je to
	   informace, ne poplach. */
	.sek-dev {
		margin-left: 0.45rem;
		padding: 0 7px;
		border: 1px solid var(--border-strong);
		border-radius: 999px;
		font-size: var(--fs-2xs);
		color: var(--text-faint);
		vertical-align: 1px;
	}
	/* Varování před zapnutím sekce pro vývojáře — stejný jazyk jako
	   potvrzovací dialogy v Programs. */
	.dlg-backdrop {
		position: fixed;
		inset: 0;
		background: rgba(8, 9, 11, 0.62);
		display: grid;
		place-items: center;
		z-index: 40;
	}
	.dlg {
		width: min(560px, 92vw);
		background: #16171c;
		border: 1px solid var(--border-strong);
		border-radius: var(--radius-lg);
		padding: 20px 22px;
		outline: none;
	}
	.dlg h2 {
		font-size: 1.05rem;
		margin: 0 0 10px;
	}
	.dlg-text {
		margin: 0 0 12px;
		font-size: var(--fs-md);
		color: var(--text-dim);
		line-height: 1.5;
	}
	.dlg-actions {
		display: flex;
		justify-content: flex-end;
		gap: 8px;
		margin-top: 16px;
	}
	.dlg-btn {
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		color: var(--text);
		font: inherit;
		font-size: var(--fs-lg);
		padding: 7px 14px;
		cursor: pointer;
	}
	.dlg-btn:hover {
		border-color: var(--border-strong);
	}
	.dlg-btn.primary {
		border-color: color-mix(in srgb, var(--warn) 50%, transparent);
		color: var(--warn);
	}
	.dlg-btn.danger {
		border-color: color-mix(in srgb, var(--danger) 50%, transparent);
		color: var(--danger);
	}
	.sw.danger.on {
		border-color: var(--danger);
		background: color-mix(in srgb, var(--danger) 25%, transparent);
	}
	.sw.danger.on .knob {
		background: var(--danger);
	}
	.sw.sm {
		width: 30px;
		height: 17px;
	}
	.sw.sm .knob {
		width: 11px;
		height: 11px;
	}
	.sw.sm.on .knob {
		transform: translateX(13px);
	}
	.opt:hover .row-name {
		color: var(--accent, var(--text));
	}
	/* Verze: současná, a když je co, i ta nová za šipkou. */
	.hk {
		padding: 3px 9px;
		border: 1px solid var(--border-strong);
		border-radius: 5px;
		background: var(--surface);
		font-family: 'Fira Mono', monospace;
		font-size: var(--fs-sm);
		color: var(--text);
	}
	.hk.snimam {
		color: var(--ok);
		border-color: color-mix(in srgb, var(--ok) 50%, transparent);
	}
	.ver-vals {
		gap: 0.35rem;
	}
	.ver-now {
		color: var(--text-dim);
	}
	.ver-arrow {
		color: var(--text-faint);
	}
	.ver-new {
		color: var(--ok);
	}
	.zdroj-stav {
		font-size: var(--fs-sm);
		color: var(--text-dim);
	}
	.zdroj-stav.aktivni {
		color: var(--ok);
	}
	/* Krátké bliknutí po dokončení kontroly.
	   Kontrola běží každých 30 s a většinou nic nezmění, takže bez
	   téhle odezvy nešlo poznat, že tlačítko vůbec něco udělalo. */
	.ver-vals.flash {
		animation: ver-flash 1s ease-out;
	}
	@keyframes ver-flash {
		0% {
			background: color-mix(in srgb, var(--ok) 30%, transparent);
			box-shadow: 0 0 0 4px color-mix(in srgb, var(--ok) 18%, transparent);
			border-radius: 4px;
		}
		100% {
			background: transparent;
			box-shadow: none;
			border-radius: 4px;
		}
	}
	/* Přepínač — geometrie 1:1 s tím v Po spuštění, ať je to napříč
	   aplikací tentýž prvek, ne dva podobné. */
	.sw {
		position: relative;
		flex: none;
		width: 38px;
		height: 21px;
		margin-top: 1px;
		border-radius: 999px;
		border: 1px solid var(--border-strong);
		background: var(--panel);
		transition:
			background 0.18s ease,
			border-color 0.18s ease;
	}
	.sw .knob {
		position: absolute;
		top: 2px;
		left: 2px;
		width: 15px;
		height: 15px;
		border-radius: 50%;
		background: var(--text-faint);
		transition:
			transform 0.18s ease,
			background 0.18s ease;
	}
	.sw.on {
		background: color-mix(in srgb, var(--ok) 26%, transparent);
		border-color: color-mix(in srgb, var(--ok) 55%, transparent);
	}
	.sw.on .knob {
		transform: translateX(17px);
		background: var(--ok);
		box-shadow: var(--glow-ok);
	}
	/* Verze: tři údaje vedle sebe, popisky ve stejném jazyce jako
	   jinde v aplikaci (mono verzálky). */
	/* Poznámka o soukromí — modrý štít, ne varování. Je to ujištění,
	   ne problém. */
	.v-btn :global(svg) {
		vertical-align: -2px;
		margin-right: 5px;
	}
	:global(.pc-spin) {
		animation: pc-spin 1.1s linear infinite;
	}
	@keyframes pc-spin {
		to {
			transform: rotate(360deg);
		}
	}
	.v-btn {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		padding: 6px 13px;
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		background: var(--surface);
		color: var(--text-dim);
		font: inherit;
		font-size: var(--fs-sm);
		cursor: pointer;
		white-space: nowrap;
	}
	.v-btn:disabled {
		opacity: 0.6;
		cursor: default;
	}
	.v-btn:hover:not(:disabled) {
		background: var(--surface-hover);
		color: var(--text);
	}
	.v-btn.primary {
		background: var(--warn);
		border-color: var(--warn);
		color: #1b1200;
		font-weight: 600;
	}
	.v-btn.primary:hover:not(:disabled) {
		filter: brightness(1.12);
	}
	.v-btn:disabled {
		opacity: 0.6;
		cursor: wait;
	}
	.tiles {
		display: flex;
		gap: 0.8rem;
	}
	.tile {
		display: flex;
		flex-direction: column;
		gap: 0.3rem;
		min-width: 130px;
		padding: 0.7rem 0.9rem;
		border: 1px dotted var(--border-strong);
		border-radius: var(--radius);
	}
	.tile .val {
		font-size: 1.15rem;
		color: var(--accent);
	}
	/* Překročený rozpočet — jediný význam, kdy tu smí být barva. */
	.tile .val.over {
		color: var(--warn);
	}
	.empty {
		margin: 0.6rem 0;
	}
</style>
