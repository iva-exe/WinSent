// Záložní ikony z lucide — poslední stupeň řetězu ikon, když proces,
// program ani soubor vlastní ikonu nemá (a nepomohl ani hostitel přes
// `query_fallback_icon`: logo balíčku, DisplayIcon, zástupce, ikona
// značky). Prázdný rámeček ani generické „okýnko" Windows se nekreslí
// nikde — vypadá jako závada.
//
// Čistý modul bez Svelte: vrací JMÉNA ikon (klíče `IKONY`
// v lib/ZalozniIkona.svelte), ať se mapa dá testovat v Node
// (tests/ikonycheck.mjs).

/// Systémové procesy Windows → ikona podle toho, co proces dělá.
/// Vybrané záměrně: tyhle procesy ikonu v .exe nemají (nebo jen obecné
/// okno) a v seznamu jich běží desítky, takže jedna ikona Windows pro
/// všechny by nic neřekla.
const PROCESY = {
	// Jádro a paměť — pseudo-procesy bez .exe.
	system: 'cpu',
	'secure system': 'cpu',
	'system idle process': 'cpu',
	idle: 'cpu',
	interrupts: 'cpu',
	'system interrupts': 'cpu',
	registry: 'database',
	'memory compression': 'memory',
	vmmem: 'server',
	vmmemwsl: 'server',
	'vmcompute.exe': 'server',
	'vmwp.exe': 'server',
	// Start systému a relace.
	'smss.exe': 'shield',
	'csrss.exe': 'shield',
	'wininit.exe': 'shield',
	'services.exe': 'shield',
	'consent.exe': 'shield',
	// Přihlášení a pověření.
	'winlogon.exe': 'klic',
	'logonui.exe': 'klic',
	'lsass.exe': 'klic',
	'lsaiso.exe': 'klic',
	'credentialuibroker.exe': 'klic',
	'sppsvc.exe': 'klic',
	// Hostitelé služeb a COM.
	'svchost.exe': 'sluzba',
	'dllhost.exe': 'boxy',
	'runtimebroker.exe': 'boxy',
	'rundll32.exe': 'boxy',
	'taskhostw.exe': 'vrstvy',
	'sihost.exe': 'vrstvy',
	'backgroundtaskhost.exe': 'vrstvy',
	'applicationframehost.exe': 'panely',
	'startmenuexperiencehost.exe': 'panely',
	'shellexperiencehost.exe': 'panely',
	'shellhost.exe': 'panely',
	'lockapp.exe': 'zamek',
	'widgets.exe': 'mrizka',
	'widgetservice.exe': 'mrizka',
	// Obraz, zvuk, tisk, písma, vstup.
	'dwm.exe': 'monitor',
	'audiodg.exe': 'zvuk',
	'spoolsv.exe': 'tisk',
	'printisolationhost.exe': 'tisk',
	'fontdrvhost.exe': 'pismo',
	'ctfmon.exe': 'klavesnice',
	'textinputhost.exe': 'klavesnice',
	'tabtip.exe': 'klavesnice',
	// Hledání.
	'searchindexer.exe': 'hledat',
	'searchhost.exe': 'hledat',
	'searchapp.exe': 'hledat',
	'searchui.exe': 'hledat',
	'searchprotocolhost.exe': 'hledat',
	'searchfilterhost.exe': 'hledat',
	// Zabezpečení Windows.
	'msmpeng.exe': 'stit',
	'nissrv.exe': 'stit',
	'mpdefendercoreservice.exe': 'stit',
	'mpcmdrun.exe': 'stit',
	'securityhealthservice.exe': 'stit',
	'securityhealthsystray.exe': 'stit',
	'securityhealthhost.exe': 'stit',
	'smartscreen.exe': 'stit',
	'sgrmbroker.exe': 'stit',
	// Správa a telemetrie.
	'wmiprvse.exe': 'aktivita',
	'wmiapsrv.exe': 'aktivita',
	'unsecapp.exe': 'aktivita',
	'compattelrunner.exe': 'aktivita',
	'devicecensus.exe': 'aktivita',
	'msdtc.exe': 'database',
	'vssvc.exe': 'disk',
	'werfault.exe': 'chyba',
	'wermgr.exe': 'chyba',
	// Aktualizace.
	'trustedinstaller.exe': 'aktualizace',
	'tiworker.exe': 'aktualizace',
	'usocoreworker.exe': 'aktualizace',
	'mousocoreworker.exe': 'aktualizace',
	'musnotification.exe': 'aktualizace',
	'wuauclt.exe': 'aktualizace',
	'sihclient.exe': 'aktualizace',
	// Konzole.
	'conhost.exe': 'terminal',
	'openconsole.exe': 'terminal',
	'windowsterminal.exe': 'terminal',
	'wsl.exe': 'terminal',
	'wslhost.exe': 'terminal',
	'wslservice.exe': 'terminal',
	// Zařízení a síť.
	'wudfhost.exe': 'zasuvka',
	'dashost.exe': 'zasuvka',
	'wlanext.exe': 'wifi',
	// Hry.
	'gamebar.exe': 'hra',
	'gamebarftserver.exe': 'hra',
	'gameinputsvc.exe': 'hra',
	'gamingservices.exe': 'hra',
	'gamingservicesnet.exe': 'hra'
};

/// Je identita systémová — proces Windows (`os:`) nebo chráněný proces,
/// ke kterému služba nesmí ani na cestu (`name:`, typicky System,
/// Registry, Secure System)? Jen u nich se systémová mapa použije:
/// podvržený `lsass.exe` ze Stažených má jinou identitu a štít nedostane.
/// Chybějící klíč systémový NENÍ — řádek bez identity (historie,
/// volající bez klíče) o původu procesu nic neví.
export function systemovyKlic(klic) {
	return !!klic && (klic.startsWith('os:') || klic.startsWith('name:'));
}

/// Ikona systémového procesu podle jména image (malá písmena nevadí).
/// null = proces v mapě není.
export function ikonaProcesu(jmeno) {
	if (!jmeno) return null;
	return PROCESY[jmeno.trim().toLowerCase()] ?? null;
}

/// Ikona řádku procesu: systémová mapa jen pro systémové identity.
export function ikonaProcesuProKlic(jmeno, klic) {
	return systemovyKlic(klic) ? ikonaProcesu(jmeno) : null;
}

/// Poslední možnost pro řádek procesu bez ikony: chráněný systémový
/// proces bez cesty → procesor, ostatní → null (AppIcon pak kreslí
/// monogram z názvu, který řádky od sebe odliší).
export function posledniIkonaProcesu(klic) {
	return klic && (klic.startsWith('name:') || klic.startsWith('os:')) ? 'cpu' : null;
}

/// Ikony podle typu položky — pro řádky, které vlastní ikonu mít
/// nemohou (služba, ovladač, úloha…), ať se nikde nekreslí prázdno.
export const IKONA_TYPU = {
	proces: 'krabice',
	sluzba: 'sluzba',
	aplikace: 'balik',
	program: 'krabice',
	soubor: 'soubor',
	slozka: 'slozka',
	balicek: 'balik',
	ovladac: 'cip',
	zarizeni: 'komponenta',
	sit: 'sit',
	disk: 'disk',
	uloha: 'kalendar',
	nastaveni: 'nastaveni',
	uzivatel: 'uzivatel'
};

/// Všechna jména, která tenhle modul může vrátit (kontrola, že je
/// ZalozniIkona umí nakreslit — tests/ikonycheck.mjs).
export function vsechnaJmena() {
	return [...new Set([...Object.values(PROCESY), ...Object.values(IKONA_TYPU), 'cpu'])];
}

/// Cesta k .exe z příkazové řádky položky po spuštění (StartupRow pole
/// exe_path nemá — je jen ve služebním BootItem). Stejně jako
/// collector-boot exe_from_command: v uvozovkách do další uvozovky,
/// jinak po první `.exe`. %VAR% se tu nerozvíjí — volající, které
/// potřebují existující soubor (ikona, Průzkumník), si takovou cestu
/// odfiltrují samy.
export function cestaZPrikazu(cmd) {
	const c = (cmd ?? '').trim();
	let p;
	if (c.startsWith('"')) {
		const end = c.indexOf('"', 1);
		p = end < 0 ? c.slice(1) : c.slice(1, end);
	} else {
		const at = c.toLowerCase().indexOf('.exe');
		if (at < 0) return null;
		p = c.slice(0, at + 4);
	}
	return p.toLowerCase().endsWith('.exe') ? p : null;
}

/// Plná místní cesta, se kterou se dá jít za hostitelem pro ikonu:
/// `X:\…` bez nerozvinutých %VAR%. Jinak prázdný řetězec. UNC
/// (`\\server\…`) ne — už pouhé zjištění, jestli soubor existuje, by
/// otevřelo SMB spojení a serveru poslalo přihlašovací údaje uživatele.
export function plnaCesta(p) {
	return p && /^[a-z]:\\/i.test(p) && !p.includes('%') ? p : '';
}
