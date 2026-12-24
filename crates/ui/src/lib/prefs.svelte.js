// Zobrazovací předvolby UI pro celou aplikaci. Nejde o nastavení
// systému — Winsent nic nepřepíná ani neskrývá před Windows; tohle
// říká jen to, co se má v aplikaci ukazovat.
//
// Stav je $state, aby se přepnutí v Settings projevilo okamžitě i na
// stránce, která je zrovna otevřená. Ukládá se do localStorage, aby
// volba přežila restart. Modul se vyhodnocuje jen ve WebView (SSR i
// prerender jsou v +layout.js vypnuté), takže localStorage tu je.
import { SEKCE } from '$lib/sections.js';

const KEY = 'winsent.prefs';

const DEFAULTS = {
	// Prázdné (0bajtové) soubory bývají legitimní dočasné soubory
	// aplikací — zámky, značky, rozdělaná stahování. Nabízet je jako
	// „smetí k úklidu" by svádělo mazat cizí funkční věci, proto se
	// ve výchozím stavu neukazují.
	showZeroByte: false,

	// Startovací položky, které patří Windows, se neukazují. Přepnout
	// se nedají tak jako tak (zakazuje to validační vrstva ve službě),
	// takže by to byl jen dlouhý seznam řádků k ničemu — a mezi nimi by
	// zapadlo to, co uživatel opravdu ovlivnit může. Zapnout jde
	// k náhledu.
	showSystemStartup: false,

	// Nulové hodnoty v seznamu Tasks: „0.0 %" (výchozí, jako Správce
	// úloh), nebo pomlčka — pak jsou na první pohled vidět jen procesy,
	// které něco dělají. Jen zobrazení; řazení i součty jdou dál
	// z čísel.
	nulaJakoPomlcka: false,

	// Pravý panel v Programs: false = soubory, true = náhled procesů.
	programyNahled: false,

	// Network: 'seznam' | 'mapa' | 'lan'.
	sitPohled: 'seznam',
	// Na mapě i místa za posledních 24 hodin, se kterými teď spojení není.
	sitNedavne: false,

	// Sekce, které se v aplikaci neukazují (cesty jako '/network').
	// Je to čistě zobrazení: nic se tím nevypíná, služba měří dál
	// a data zůstávají — jen se to, co uživatel nepoužívá, neplete
	// do cesty. Ve výchozím stavu je zapnuté všechno kromě sekcí pro
	// vývojáře (viz `devtoolsPovoleno`).
	hiddenSections: [],

	// Sekce pro vývojáře (`vyvojar` v sections.js) se ukáže, jen když
	// ji uživatel výslovně zapnul a potvrdil varování. Samotný seznam
	// skrytých sekcí na to nestačí: kdo kdy sekce přepínal, má ho
	// uložený bez '/devtools', a nová sekce by se mu objevila sama.
	devtoolsPovoleno: false
};

/// Cesty sekcí pro vývojáře.
const VYVOJARSKE = SEKCE.filter((s) => s.vyvojar).map((s) => s.href);

/// Patří sekce mezi nástroje pro vývojáře (zapíná se s varováním)?
export function jeVyvojarska(href) {
	return VYVOJARSKE.includes(href);
}

function load() {
	let v;
	try {
		v = { ...DEFAULTS, ...JSON.parse(localStorage.getItem(KEY) ?? '{}') };
		// Do verze 0.1.0+20261224 byla volba jen „mapa ano/ne".
		if (v.sitMapa === true && v.sitPohled === 'seznam') v.sitPohled = 'mapa';
		delete v.sitMapa;
		// Poškozený obsah nesmí shodit navigaci — ta se ze seznamu
		// skrytých sekcí odvozuje při každém vykreslení.
		v.hiddenSections = Array.isArray(v.hiddenSections)
			? v.hiddenSections.filter((h) => typeof h === 'string')
			: [];
	} catch {
		v = { ...DEFAULTS, hiddenSections: [] };
	}
	// Nepovolené vývojářské sekce jsou skryté vždycky — i u uloženého
	// seznamu, který o nich ještě neví. Navigace, Home i přesměrování
	// z vypnuté stránky pak čtou jen `hiddenSections` jako u každé jiné
	// sekce a nemusí o výjimce vědět.
	if (v.devtoolsPovoleno !== true) {
		v.devtoolsPovoleno = false;
		for (const h of VYVOJARSKE) if (!v.hiddenSections.includes(h)) v.hiddenSections.push(h);
	}
	return v;
}

export const prefs = $state(load());

export function setPref(name, value) {
	prefs[name] = value;
	try {
		localStorage.setItem(KEY, JSON.stringify({ ...prefs }));
	} catch {
		/* bez úložiště volba platí aspoň do zavření okna */
	}
}

/// Ukazuje se sekce v aplikaci?
export function sekceViditelna(href) {
	return !prefs.hiddenSections.includes(href);
}

/// Zapne nebo vypne jednu sekci.
///
/// U sekce pro vývojáře se s tím mění i `devtoolsPovoleno` — varování
/// před zapnutím ukazuje Nastavení, sem se chodí až po potvrzení.
export function prepniSekci(href, zapnout) {
	if (jeVyvojarska(href)) prefs.devtoolsPovoleno = zapnout;
	const bez = prefs.hiddenSections.filter((h) => h !== href);
	setPref('hiddenSections', zapnout ? bez : [...bez, href]);
}

/// „Zapnout vše" v Nastavení. Sekce pro vývojáře se tím nezapíná — ta
/// jde jen jednotlivě a přes varování; hromadné tlačítko by ho obešlo.
export function zapnoutVse() {
	setPref(
		'hiddenSections',
		prefs.devtoolsPovoleno ? [] : prefs.hiddenSections.filter((h) => jeVyvojarska(h))
	);
}

/// Kam jít, když se má otevřít sekce, kterou si uživatel vypnul.
///
/// Nastavení je poslední záchrana: vypnout ho nejde, takže se z prázdné
/// navigace dá vždycky dostat zpátky.
export function prvniViditelnaSekce(preferovana = '/tasks') {
	if (sekceViditelna(preferovana)) return preferovana;
	return SEKCE.find((s) => sekceViditelna(s.href))?.href ?? '/settings';
}
