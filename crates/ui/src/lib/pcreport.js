// Záznam o celém počítači — textový soubor pro člověka i pro model.
//
// Stejný účel i tvar jako záznam o incidentu (routes/incidents): pošle
// se někomu, kdo tomu rozumí, a musí být čitelný bez téhle aplikace.
// Proto prostý text s popisky, ne JSON: model i člověk potřebují vědět,
// co které číslo znamená, a hlavičky sekcí jsou zároveň orientační body.
//
// CO SE DO ZÁZNAMU NEDÁVÁ: obsah disku. Žádné seznamy souborů, složek,
// duplicit ani prázdných souborů, žádné mapy instalací. Cesty k PROGRAMŮM
// (příkazy po spuštění, moduly v hlášení o pádu, stránkovací soubor)
// zůstávají — bez nich nejde poznat třeba podvržené exe mimo Program
// Files —, jen se v nich maskuje jméno profilu. Text u tlačítka i hlavička
// záznamu to musí říkat stejně: dřív slibovaly „žádné cesty" a uživatel
// na to spoléhal, když soubor posílal dál.
// Z celé sekce Files jde do záznamu jen technika disků — model, zdraví,
// teplota, kapacita svazků. Uživatel si tenhle soubor někam pošle
// a v cestách typu `C:\Users\Jméno\Dokumenty\…` je víc o něm samotném
// než o stavu počítače.
//
// Odesílání odsud nikam nevede: soubor se uloží do Stažených souborů
// a co s ním bude dál, rozhoduje uživatel.

const SEP = '='.repeat(72);
const SUB = '-'.repeat(72);

import { anycast, jmenoMesta, jmenoZeme, letisteZeJmena, naInternetu } from './mapa.js';
import { radkyAta, stavDisku, typDisku } from './smart.js';

// ── Skrývání identifikujících údajů ────────────────────────────────
//
// Záznam se posílá dál, takže z něj musí ven to, co identifikuje
// uživatele nebo jeho síť — ale tak, aby zbytek zůstal analyzovatelný.
// Proto se maskuje, nemaže: „192.168.x.x → 151.101.x.x, port 443,
// established" pořád říká, co se dělo, jen už ne komu to patří.
//
// Co se maskuje a proč:
//   · IP adresy — vlastní i protistrany. Vlastní veřejná IP je přímý
//     identifikátor, lokální prozrazuje topologii sítě.
//   · MAC — zůstává první polovina (výrobce karty, ta se hodí),
//     zbytek pryč: celá MAC je jedinečné číslo zařízení.
//   · SSID Wi-Fi — jméno sítě jde v databázích wardrivingu přeložit
//     na adresu domu. Tohle je z celého záznamu nejcitlivější údaj.
//   · SID účtu — část pro stroj pryč, RID zůstává (500 = Administrator,
//     1001 = první uživatel), protože ten nese význam. SID z Entra
//     (S-1-12-1-…) pryč celý: je to zakódované GUID objektu v tenantu.
//   · cesty do profilu — jméno složky uživatele nahrazeno.
//   · jména účtů a počítače — pryč všude, i mimo cesty. Přihlašovací
//     jméno je často celé jméno člověka a lezlo ven i z míst jako
//     „lwjgl_IVA" nebo „Roblox Player for IVA".
//   · jména serverů — jen hlavní doména. Reverzní jméno v sobě běžně
//     nese celou IP adresu (93.243.107.34.bc.googleusercontent.com).
//   · složky uživatele mimo AppData, cíle mazání, jména projektů.
//   · e-maily, hesla a tokeny v příkazech.
//   · jména zařízení, která mohl dát majitel, a názvy svazků.

const RE_IPV4 = /\b(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\b/g;
// IPv6 jen v podobách, které čas ani nic jiného nenapodobí: plných osm
// skupin, nebo zkrácený zápis s „::" chycený CELÝ (i s IPv4 na konci).
// Dřívější volný vzor „2 až 7 skupin" bral i čas 18:04:12 a u fe80::…
// chytil jen kus za „::", takže v textu zůstal prefix i půlka
// identifikátoru rozhraní.
//
// Okraje: shoda nesmí začít uprostřed delší adresy (před ní celá hex
// skupina s dvojtečkou nebo „::"), ale samotná dvojtečka před ní
// („IPv6:fe80::…") ani za ní („…:7334: timed out") ji rušit nesmí —
// dřívější „žádná dvojtečka kolem" pustilo v chybových hláškách celou
// adresu.
const H6 = '[0-9A-Fa-f]{1,4}';
const RE_IPV6 = new RegExp(
	`(?<!\\w)(?<!(?:^|[^\\w:])${H6}:)(?<!::)(?:(?:${H6}:){7}${H6}` +
		`|(?:${H6}:){1,7}:(?:${H6}(?::${H6}){0,6})?` +
		`|::(?:${H6}(?::${H6}){0,6})?)` +
		`(?:\\.\\d{1,3}){0,3}(?!\\w|:[0-9A-Fa-f:])`,
	'g'
);
const RE_MAC = /\b(?:[0-9A-Fa-f]{2}[:-]){5}[0-9A-Fa-f]{2}\b/g;
const RE_SID = /\bS-1-5-21-\d+-\d+-\d+-(\d+)\b/g;
// Účty a skupiny z Entra (Azure AD). Všechny čtyři části dohromady jsou
// GUID objektu v tenantu — celosvětově jednoznačný identifikátor člověka
// nebo firmy. RID tu žádný význam nenese, takže jde pryč celé.
const RE_SID_ENTRA = /\bS-1-12-1-\d+-\d+-\d+-\d+\b/g;
// Čtyřdílné číslo za slovem „verze/version" je verze, ne adresa.
// Hlášení o pádu píše „Verze modulu: 2.1.0.12" a maska z toho dělala
// 2.1.x.x — přesně ten údaj, kvůli kterému se detail čte. Daň: IP
// zapsaná hned za slovem „version" projde nemaskovaná; to se ve volném
// textu, který sem chodí, prakticky neděje.
// Slovo verze musí začínat jako slovo: „conversion" ani „konverze"
// verzi neohlašují a IP za nimi se maskovat musí.
const RE_PRED_VERZI = /(?<!\p{L})(?:verz\p{L}*|version|ver\.)(?:\s+\p{L}+)?["']?\s*[:=]?\s*["']?$|\b(?:jdk|jre)-?$|\.(?:exe|dll)<\/Data>\s*<Data>$|version\s*\nSig\[\d+\]\.Value=$|0x[0-9a-f]{16}\s+\d+\s+$/iu;
// Oddělovač může být obojí. Registr obsahuje, co do něj instalátor
// zapsal, a Windows si poradí s `C:/Users/Jméno` stejně jako
// s `C:\Users\Jméno` — jenže maska hlídající jen zpětné lomítko takový
// řádek pustí dál. Naměřeno na položce po spuštění pro Movavi:
// `C:/Users/IVA/AppData/Roaming\Movavi…` prošla nemaskovaná, přestože
// všechny ostatní cesty v témž souboru maskované byly.
//
// Síťová cesta `\\server\Users\Jméno` nemá písmeno disku, proto je
// začátek volitelný.
//
// Oddělovač smí být i zdvojený. Detail incidentu a událostí jde do
// záznamu jako SUROVÝ JSON, kde je každé zpětné lomítko zapsané dvakrát
// (`C:\\Users\\Jan Novak\\…`). Maska, která trvala na jednom, takový
// řádek pustila celý — a s ním jméno uživatele. Naměřeno na detailu
// pádu Discordu a na události proc_crash.
const RE_PROFILE =
	/((?:[A-Za-z]:|\\{2,4}[^\\/]+)[\\/]{1,2}Users[\\/]{1,2})([^\\/:*?"<>|\r\n]+)/gi;

// Složky pod C:\Users, které nepatří žádnému člověku. Maskovat je nemá
// co chránit a výstup to jen znečistí: `C:\Users\All Users` se dřív
// zapsalo jako `C:\Users\<uživatel> Users`.
const NEPROFILY = ['all users', 'default user', 'default', 'public', 'desktop.ini'];

// Jména profilových složek z tohohle stroje, malými písmeny. Plní je
// nastavMasku ze seznamu účtů — jinak nejde poznat, kde jméno s mezerou
// končí a kde začíná zbytek věty.
let profilyStroje = [];
// Poslední průchod (bezJmen) se jmény z tohohle stroje; plní nastavMasku.
let maska = (t) => t;

/// Předá masce jména účtů (query_users) a počítače (report_ident).
///
/// Profilová složka se jmenuje podle přihlašovacího jména, takže tohle
/// je jediný spolehlivý způsob, jak poznat, kde jméno s mezerou
/// („Jan Novak") končí. Nejdelší napřed, aby „Jan" nesebral shodu
/// „Jan Novak". Přidává se i jméno přihlášeného účtu pro případ, že se
/// seznam účtů nepodařilo načíst.
export function nastavMasku(users, ident) {
	const [pocitac, ...dalsi] = ident?.jmena ?? [];
	profilyStroje = [
		...(users?.users ?? []).map((u) => u.name),
		users?.current_user,
		...(users?.users ?? []).map((u) => u.full_name),
		...dalsi
	]
		.filter((n) => typeof n === 'string' && n.trim())
		.map((n) => n.trim().toLowerCase())
		.sort((a, b) => b.length - a.length);
	const jmena = profilyStroje;
	maska = (t) => bezJmen(t, jmena, pocitac);
}

/// Volný text zamaskovaný celý, i se jmény — pro záznam o incidentu.
export function zamaskuj(v) {
	return maska(clean(v));
}

// Nahradí jméno profilové složky, ať už obsahuje mezery, nebo ne.
//
// Maska dřív brala jen souvislý shluk bez bílých znaků, takže u účtu
// „Jan Novak" (profil C:\Users\Jan Novak) zůstalo v záznamu příjmení:
// `C:\Users\<uživatel> Novak`. Rozšířit znakovou třídu o mezeru samo
// o sobě nestačí — cesta se v textu občas objeví bez pokračování
// a za ní věta, kterou by maska spolkla taky.
//
// Rozhoduje proto ZNAK ZA SHODOU. Když za jménem následuje lomítko
// nebo uvozovka, je jisté, že celá shoda je jméno složky, a maskuje
// se celá i s mezerami. Když shoda končí koncem řádku, je to nejspíš
// věta — tam se zkusí skutečná jména účtů z tohohle stroje a teprve
// když žádné nesedí, maskuje se jen první slovo (chování před opravou).
function maskProfilovouSlozku(m, zaklad, zbytek, offset, cely) {
	const lc = zbytek.toLowerCase();
	// Složky, které nepatří člověku, se nechávají být.
	for (const n of NEPROFILY) {
		if (lc === n) return m;
	}
	const za = cely[offset + m.length];
	if (za === '\\' || za === '/' || za === '"' || za === "'") {
		return zaklad + '<uživatel>';
	}
	for (const n of profilyStroje) {
		if (lc === n) return zaklad + '<uživatel>';
		if (lc.startsWith(n) && /[\s.,;)]/.test(zbytek[n.length])) {
			return zaklad + '<uživatel>' + zbytek.slice(n.length);
		}
	}
	const prvni = zbytek.search(/\s/);
	return prvni < 0 ? zaklad + '<uživatel>' : zaklad + '<uživatel>' + zbytek.slice(prvni);
}

/// Adresy, které nikoho neidentifikují — nechávají se celé.
const KEEP_IP = new Set(['0.0.0.0', '255.255.255.255', '::', '::1']);

function maskIp(v) {
	const s = String(v ?? '').trim();
	if (!s) return s;
	if (KEEP_IP.has(s) || s.startsWith('127.')) return s;
	if (s.includes(':')) {
		// IPv6: první dvě skupiny (rozsah poskytovatele) a zbytek pryč.
		const parts = s.split(':');
		return `${parts[0]}:${parts[1] ?? ''}:…`;
	}
	const o = s.split('.');
	return o.length === 4 ? `${o[0]}.${o[1]}.x.x` : s;
}

function maskMac(v) {
	const s = String(v ?? '').trim();
	if (!s) return s;
	const p = s.split(/[:-]/);
	return p.length === 6 ? `${p[0]}:${p[1]}:${p[2]}:xx:xx:xx` : 'xx:xx:xx:xx:xx:xx';
}

/// Volný text (příkazy, hlášení o pádech, cíle zásahů). Prochází
/// všemi vzory naráz — do těchhle řetězců nevidíme dopředu, takže se
/// spoléhat na strukturu nedá.
function clean(v) {
	let s = String(v ?? '');
	if (!s) return s;
	// Hotové masky se do textu vrací až na konci. Jinak je další vzor
	// prohnal znovu: z MAC „9C:6B:00:xx:xx:xx" udělal IPv6 vzor
	// „9C:6B:…" a zmizel i výrobce, který měl zůstat.
	const hotove = [];
	const odloz = (t) => `\u0000${hotove.push(t) - 1}\u0000`;
	s = s.replace(RE_MAC, (m) => odloz(maskMac(m)));
	s = s.replace(RE_IPV6, (m) => odloz(KEEP_IP.has(m) ? m : maskIp(m)));
	s = s.replace(RE_IPV4, (m, off, cely) =>
		RE_PRED_VERZI.test(cely.slice(Math.max(0, off - 40), off)) ? m : maskIp(m)
	);
	s = s.replace(RE_SID, (_m, rid) => `S-1-5-21-<stroj>-${rid}`);
	s = s.replace(RE_SID_ENTRA, 'S-1-12-1-<tenant>');
	s = s.replace(RE_PROFILE, maskProfilovouSlozku);
	s = s.replace(RE_SLOZKY, (_m, a, b, c) => `${a}${/^onedrive/i.test(b) ? 'OneDrive' : b}${c}…${c}`);
	s = s.replace(RE_POCITAC, '$1<počítač>$2');
	s = skryjTajne(s);
	return s.replace(/\u0000(\d+)\u0000/g, (_m, i) => hotove[Number(i)]);
}

function maskList(a) {
	return (a ?? []).map(maskIp).join(', ');
}

// Tajemství v příkazech a hlášeních. Tvary jsou tytéž jako v masce
// můstku pro Clauda (src-tauri/src/mcp/maska.rs) a hlídá je maskcheck;
// nový tvar patří na obě místa.
//
// Celá jména voleb („pass") a kusy slov („db_password").
const TAJNE =
	'(?:[\\w-]*(?:token|passw(?:or)?d|passphrase|pwd|heslo|secret|api[-_]?key|access[-_]?key|auth[-_]?key|license[-_]?key|credential|connectionstring)[\\w-]*|(?:[\\w-]*[-_])?(?:pass|pw|pin|psk|key))';
const RE_TAJNE_ROVNA = new RegExp(
	`((?:^|[^\\p{L}\\p{N}])${TAJNE}(?:\\\\?["']|&quot;)?\\s*[=:]\\s*)(\\\\"[^"]*"|"(?:\\\\.|[^"\\\\])*"|'[^']*'|&quot;.*?&quot;|[^\\s"'&,}]+)`,
	'giu'
);
const RE_TAJNE_PREP = new RegExp(
	`((?:^|[\\s"'])(?:--?|/)${TAJNE}\\s+)("[^"]*"|'[^']*'|[^\\s"'-]\\S*)`,
	'giu'
);
// Volba v příkazu: heslo sahá až k mezeře, i s čárkou nebo „&".
const RE_TAJNE_VOLBA = new RegExp(
	`((?:^|[\\s"'])(?:--?|/)${TAJNE}[=:])("(?:\\\\.|[^"\\\\])*"|'[^']*'|[^\\s"']+)`,
	'giu'
);
// Přihlašovací jméno, případně i s heslem za dvojtečkou.
const RE_PRIHLASENI =
	/((?:^|\s)(?:--?(?:proxy-)?user(?:name)?(?:\s+|=)|\/user(?:name)?:|-u\s+))("[^"]*"|'[^']*'|[^\s"'-]\S*)/gi;
// Krátké „-p heslo" má u jiných programů jiný význam (svchost -p, -p 8080),
// takže platí jen vedle „-u" nebo u známých nástrojů.
const RE_S_HESLEM =
	/(?:^|\s)-u\b|\b(?:mysql\w*|mariadb\w*|sqlcmd|bcp|osql|psexec\w*|7z\w*|rar|winrar|unrar|sshpass|plink|pscp)(?:\.exe)?\b/i;
const RE_KRATKE_HESLO = /(\s-[pP])(\s+|[=:])?("[^"]*"|'[^']*'|[^\s"'-][^\s"']*)/g;
const RE_ULOHA_HESLO = /(\s\/r[up](?:\s+|:))("[^"]*"|[^\s"]+)/gi;
const RE_NET_USE = /(\bnet1?(?:\.exe)?\W{1,3}(?:use|user)\s)[^\n]*/gi;
const RE_NOSIC = /\b(bearer|basic)\s+[A-Za-z0-9+/._~=-]{8,}/gi;
const RE_KLICE =
	/\b(?:gh[pousr]_[A-Za-z0-9]{16,}|github_pat_\w{16,}|glpat-[\w-]{16,}|(?:sk|rk|pk)_(?:live|test)_\w{8,}|sk-[\w-]{16,}|A[KS]IA[0-9A-Z]{12,}|AIza[\w-]{20,}|npm_[A-Za-z0-9]{20,}|hf_[A-Za-z0-9]{20,}|pypi-[\w-]{20,}|xox[abprs]-[\w-]{10,}|eyJ[\w-]{8,}\.[\w-]{8,}\.[\w-]*)/g;
const RE_DLOUHY_KLIC = /[A-Za-z0-9+/=_]{40,}/g;
const RE_URL_HESLO = /(:\/\/)[^/\s@"']+@/g;
const RE_POCITAC = /(<Computer>)[^<]*(<\/Computer>)/gi;

function skryjTajne(v) {
	let s = v.replace(RE_URL_HESLO, '$1<skryto>@');
	s = s.replace(RE_NET_USE, '$1<skryto>');
	s = s.replace(RE_KLICE, '<skryto>');
	s = s.replace(RE_NOSIC, '$1 <skryto>');
	s = s.replace(RE_TAJNE_VOLBA, '$1<skryto>');
	// „OsInfo[0].Key=vermaj" v hlášení o pádu je název položky.
	s = s.replace(RE_TAJNE_ROVNA, (m, klic, _hodnota, od, cely) =>
		/^\.key/i.test(klic) && cely[od - 1] === ']' ? m : `${klic}<skryto>`
	);
	s = s.replace(RE_TAJNE_PREP, '$1<skryto>');
	s = kratkaHesla(s);
	s = s.replace(RE_PRIHLASENI, '$1<skryto>');
	return s.replace(RE_DLOUHY_KLIC, nahodnyKlic);
}

function kratkaHesla(v) {
	return v
		.replace(RE_ULOHA_HESLO, '$1<skryto>')
		.split('\n')
		.map((radek) => {
			const m = RE_S_HESLEM.exec(radek);
			if (!m) return radek;
			// „-u" může stát i až za heslem; nástroj je vždycky před ním.
			const od = m[0].trimStart().startsWith('-') ? 0 : m.index;
			return (
				radek.slice(0, od) +
				radek.slice(od).replace(RE_KRATKE_HESLO, (cele, volba, mezera, heslo) => {
					// Samotné číslo je port.
					const cislo = mezera != null && !mezera.trim() && /^\d+$/.test(heslo);
					const kratke = mezera == null && heslo.length < 3;
					return cislo || kratke ? cele : `${volba}${mezera ?? ''}<skryto>`;
				})
			);
		})
		.join('\n');
}

/// Dlouhý shluk velkých, malých písmen a číslic bývá klíč.
function nahodnyKlic(t) {
	const ma = (re) => (t.match(re)?.length ?? 0) >= 3;
	return ma(/[A-Z]/g) && ma(/[a-z]/g) && ma(/\d/g) ? '<skryto>' : t;
}
const RE_MAIL = /[\w.+-]+@[\w-]+(?:\.[\w-]+)*\.[A-Za-z]{2,}\b/g;

// Složky uživatele (Plocha, Dokumenty…) mimo AppData a tečkové složky
// nástrojů: zůstane první složka a jméno souboru, prostředek pryč —
// bývají v něm jména projektů a klientů.
const RE_SLOZKY =
	/(<uživatel>[\\/]{1,2})(?!AppData[\\/]|\.)([^\\/:*?"<>|\r\n]+)([\\/]{1,2})(?:[^\\/:*?"<>|\r\n]+[\\/]{1,2})+/gi;

/// Cesta, u které stačí vědět, na jakém je disku a co je to za typ.
/// Programové složky zůstávají celé.
function kratkaCesta(v) {
	return clean(v).replace(/([A-Za-z]:[\\/]+)((?:<uživatel>|[^"<>|*?\r\n])+)/g, (m, disk, zbytek) => {
		if (/^(windows|program files|program files \(x86\)|programdata)([\\/]|$)/i.test(zbytek)) return m;
		if (/^users[\\/]+<uživatel>[\\/]+(appdata[\\/]|\.)/i.test(m.slice(disk.length))) return m;
		const pripona = /\.[A-Za-z0-9]{1,8}$/.exec(zbytek)?.[0] ?? '';
		return `${disk}…${pripona ? '\\*' + pripona : ''}`;
	});
}

// Třídy, kde jméno zařízení dává ovladač nebo výrobce. U ostatních
// (sluchátka, telefony, tiskárny) ho může dát majitel — „AirPods – Jana" —
// a zůstane jen druh. Tentýž výčet má mcp/nastroje.rs.
const TRIDY_VYROBCE = new Set(
	(
		'battery biometric cdrom computer diskdrive display extension firmware hdc hidclass ' +
		'keyboard media monitor mouse net ports processor scsiadapter securitydevices ' +
		'smartcardreader softwarecomponent system usb usbdevice volume volumesnapshot'
	).split(' ')
);
// Spárovaná zařízení Bluetooth mají jméno od majitele v každé třídě.
const bluetooth = (id) => /BTH|BLUETOOTH/i.test(id ?? '');

/// Pro seznam zařízení nebo ovladačů vrátí `skryt(x)` a `jmeno(x, text)`.
export function jmenaZarizeni(seznam) {
	const sam = (x) =>
		bluetooth(x.hardware_id) ||
		bluetooth(x.group_key) ||
		!TRIDY_VYROBCE.has((x.class ?? '').toLowerCase());
	// Jméno skupiny může pocházet z kteréhokoliv jejího člena.
	const skupiny = new Set(seznam.filter((x) => x.group_key && sam(x)).map((x) => x.group_key));
	const skryt = (x) => sam(x) || skupiny.has(x.group_key);
	return {
		skryt,
		jmeno: (x, text) => (skryt(x) ? `(${x.class_desc || x.class || 'zařízení'})` : (text ?? ''))
	};
}

/// Server → hlavní doména („cache.google.com" → „google.com").
function domena(jmeno) {
	const j = String(jmeno ?? '').toLowerCase().replace(/\.$/, '');
	if (!j || /^[\d.:a-f]*$/.test(j)) return '';
	const d = j.split('.');
	if (d.length < 2 || /^(local|lan|home|localdomain|internal|box|arpa)$/.test(d.at(-1))) {
		return '(zařízení v místní síti)';
	}
	const n = d.at(-1).length === 2 && /^(com?|net|org|gov|edu|ac|or|ne|go|gob)$/.test(d.at(-2)) ? 3 : 2;
	return d.slice(-n).join('.');
}

// Účty Windows, které nejsou jméno člověka, a slova, která by jako
// maska rozbila půlku záznamu („User", „PC").
const VESTAVENE = /^(administrator|guest|defaultaccount|wdagutilityaccount|defaultuser\d*)$/i;
const OBECNA =
	/^(admin|administrators?|user|users|uživatel|uzivatel|host|guest|home|doma|test|pc|počítač|pocitac|desktop|laptop|windows|microsoft|system|local|public|default|game|games|gamer|steam|nvidia|intel|amd)$/i;

/// Poslední průchod celým textem: jména účtů, počítače a e-maily.
function bezJmen(text, jmena, pocitac) {
	let s = text.replace(RE_MAIL, '<e-mail>');
	const nahrad = (n, cim) => {
		const j = String(n ?? '').trim();
		if (j.length < 3 || OBECNA.test(j) || VESTAVENE.test(j)) return;
		const e = j.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
		s = s.replace(new RegExp(`(?<![\\p{L}\\p{N}])${e}(?![\\p{L}\\p{N}])`, 'giu'), cim);
	};
	nahrad(pocitac, '<počítač>');
	for (const n of jmena) nahrad(n, '<uživatel>');
	return s;
}

function ts(t) {
	if (!t) return '—';
	const d = new Date(t * 1000);
	return `${d.toLocaleDateString('cs-CZ')} ${d.toLocaleTimeString('cs-CZ')}`;
}

/// Datum bez času, ISO. Ve zkráceném sloupci vždycky přežije rok —
/// „21. 2. 2026" useknuté na deset znaků dávalo „21. 2. 202", takže
/// sloupec s datem instalace neměl žádnou informační hodnotu.
function day(t) {
	if (!t) return '';
	const d = new Date(t * 1000);
	const p = (n) => String(n).padStart(2, '0');
	return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}

/// Dovětek k řádku „Skutečně:" — prázdný, když data pokrývají celé
/// žádané okno, jinak proč začínají později.
///
/// `sluzbaOd` je start běžící služby (now − uptime z pingu). Výpadek
/// služby se smí tvrdit jen tehdy, když data začínají právě jejím
/// startem. Dřív se psal u všeho, co nezačínalo bootem — jenže boot se
/// měří z GetTickCount64 a ten po rychlém spuštění (vypnutí je ve
/// skutečnosti hibernace) i po uspání počítá od startu před několika
/// dny. Počítač vypnutý přes noc tak dostal „výpadek služby" a čtenář
/// i model hledali poruchu, která nebyla.
function procKratsiOkno(oldest, from, boot, sluzbaOd) {
	const REZERVA = 300;
	if (oldest <= from + REZERVA) return '';
	if (boot != null && Math.abs(oldest - boot) <= REZERVA) return '  — začíná startem systému';
	if (sluzbaOd != null && Math.abs(oldest - sluzbaOd) <= REZERVA) {
		return '  — začíná startem služby (čerstvá instalace nebo výpadek služby)';
	}
	return '  — starší data nejsou (počítač byl vypnutý či uspaný, nebo služba ještě neměřila)';
}

/// Doba lidsky. Sloupec „30 dnů" míchal „43200 m" a „65 min" — minuty
/// se u velkých čísel do sedmi znaků nevešly a text se ořízl uprostřed
/// jednotky. Nad hodinu a půl se proto přepíná na hodiny, nad dva dny
/// na dny.
function dur(secs) {
	if (secs == null) return '—';
	const m = Math.round(secs / 60);
	if (m < 90) return `${m} min`;
	const h = Math.round(m / 6) / 10;
	return h < 48 ? `${h} h` : `${Math.round(h / 24)} d`;
}

/// Přenesený objem.
function objem(b) {
	if (b == null) return '—';
	if (b >= 1e9) return `${(b / 1e9).toFixed(2)} GB`;
	if (b >= 1e6) return `${(b / 1e6).toFixed(1)} MB`;
	return `${(b / 1e3).toFixed(0)} kB`;
}

function gb(b) {
	return b == null ? '—' : `${(b / 1e9).toFixed(1)} GB`;
}

/// Maskuje se dřív, než se ořízne: z useknutého „<hello@balena." ani
/// z půlky jména už závěrečný průchod nic nepozná.
export function pad(s, n) {
	let t = String(s ?? '');
	if (t.length > n) t = maska(t);
	return t.padEnd(n).slice(0, n);
}

// U služeb se „zapnuto" četlo jako „běží". Typ spuštění a aktuální stav
// jsou přitom dvě nezávislé věci, takže mají i dvě různá slova.
function startLabel(x) {
	if (x.source !== 'service') return x.enabled ? 'zapnuto' : 'vypnuto';
	return x.enabled ? 'auto' : 'ručně';
}

function runLabel(x) {
	if (x.running == null) return '—';
	return x.running ? 'běží' : 'stojí';
}

// Prázdný SMART není čisté vysvědčení. „ne" ve sloupci kritické se dalo
// číst jako „disk je v pořádku", i když jsme ho ve skutečnosti vůbec
// nepřečetli (SATA, externí disk, řadič bez průchodu).
// Ovladač od Microsoftu je součást Windows — v seznamu zařízení je to
// šum, protože se nedá ani aktualizovat, ani za nic vinit.
function isMicrosoftDriver(x) {
	const m = (x.manufacturer ?? '').toLowerCase();
	return m.includes('microsoft') || m === '' || m.includes('standard');
}

// Umí ten adaptér víc než stovku? Poznává se z popisu ovladače —
// „Gigabit", „2.5G", „I219-V" a spol. Když si nejsme jistí, mlčíme.
function gigabitCapable(a) {
	const d = `${a.description ?? ''} ${a.name ?? ''}`.toLowerCase();
	if (a.kind && a.kind.toLowerCase().includes('wi')) return false;
	return /gigabit|gbe|\b2\.5g|\b5g\b|10gb|i21[0-9]|rtl81(1|6)|killer e/.test(d);
}

// Je ta verze Windows po konci podpory? Vrací větu, nebo null.
//
// Data pro tenhle závěr v záznamu byla už dřív (sestavení i označení
// verze), jen z nich nikdo závěr neudělal — a přitom je to podmínka
// všeho ostatního: systém bez záplat se nedá označit za chráněný.
//
// Termín NEZÁVISÍ JEN NA SESTAVENÍ, ale i na edici. Klíčovat to jen
// číslem sestavení znamenalo tvrdit „po konci podpory" firemnímu
// notebooku s Windows 11 Enterprise 23H2, který záplaty pořád dostává.
// Nejhorší případ byl Windows 10 IoT Enterprise LTSC 2021 (build
// 19044), podporovaný do roku 2032 — falešný poplach na dalších pět let
// zrovna na strojích v průmyslu, kde reinstalace stojí nejvíc.
//
// Data jsou publikované termíny Microsoftu, zapsané natvrdo. U edic
// LTSC a IoT se mlčí schválně: jejich termíny se liší podle konkrétního
// vydání a hádat je by bylo horší než neříct nic.
const KONEC_PODPORY = {
	// sestavení: { pro: Home/Pro, ent: Enterprise/Education }
	18363: { pro: '2021-05-11', ent: '2022-05-10' },
	19041: { pro: '2021-12-14', ent: '2021-12-14' },
	19042: { pro: '2022-05-10', ent: '2023-05-09' },
	19043: { pro: '2022-12-13', ent: '2022-12-13' },
	19044: { pro: '2023-06-13', ent: '2024-06-11' },
	19045: { pro: '2025-10-14', ent: '2025-10-14' },
	22000: { pro: '2023-10-10', ent: '2024-10-08' },
	22621: { pro: '2024-10-08', ent: '2025-10-14' },
	22631: { pro: '2025-11-11', ent: '2026-11-10' },
	26100: { pro: '2026-10-13', ent: '2027-10-12' }
};

// Do které skupiny termínů edice patří? `null` = nevíme, tedy mlčet.
function edice(product) {
	const p = (product ?? '').toLowerCase();
	if (/ltsc|ltsb|\biot\b/.test(p)) return null;
	if (/enterprise|education|server/.test(p)) return 'ent';
	if (/home|pro|core|workstation|\bn\b|windows 1[01]/.test(p)) return 'pro';
	return null;
}

function konecPodpory(o) {
	const skupina = edice(o.product);
	const den = skupina && KONEC_PODPORY[o.build]?.[skupina];
	if (!den) return null;
	const konec = Date.parse(den + 'T00:00:00Z') / 1000;
	const jmeno = `${o.product}${o.display_version ? ' ' + o.display_version : ''}`;
	// Rozšířené aktualizace (ESU) se z registru nepoznají, takže se
	// u Windows 10 přizná, že tenhle závěr má výjimku.
	const esu = o.build < 22000 ? ' (pokud nemáš placené rozšířené aktualizace ESU)' : '';
	if (Date.now() / 1000 > konec) {
		return `${jmeno} je po konci podpory (${den}) — bezpečnostní záplaty už nechodí${esu}.`;
	}
	const dnu = Math.round((konec - Date.now() / 1000) / 86400);
	if (dnu <= 180) {
		return `${jmeno} má konec podpory ${den}, tedy za ${dnu} dnů.`;
	}
	return null;
}

function parseJson(s) {
	try {
		return JSON.parse(s ?? '');
	} catch {
		return null;
	}
}

/// Disk a jeho SMART. Sériové číslo do záznamu nepatří.
function radekDisku(k) {
	const tb = (b) => (b == null ? '—' : `${(b / 1e12).toFixed(2)} TB`);
	const out = [
		`  disk ${k.index}: ${k.model} (${typDisku(k)}, firmware ${k.firmware || '—'}, ${k.rozhrani || k.sbernice || '—'})`,
		`    stav: ${stavDisku(k).text}${k.duvody.length ? ` — ${k.duvody.join('; ')}` : ''}${k.bez_smart ? ` — ${k.bez_smart}` : ''}`
	];
	if (k.zmereno_ts != null) {
		out.push(
			`    teplota ${k.temp_c ?? '—'} °C (mez ${k.temp_mez ?? '—'}, nejvíc ${k.temp_nejvyssi ?? '—'}), opotřebení ${k.used_pct ?? '—'} %, rezerva ${k.spare_pct ?? '—'} %`,
			`    provoz ${k.power_on_hours ?? '—'} h, zapnutí ${k.zapnuti ?? '—'}, nečekaná vypnutí ${k.nahla_vypnuti ?? '—'}, zapsáno ${tb(k.zapsano)}, přečteno ${tb(k.precteno)}, chyby dat ${k.chyby_dat ?? '—'}`
		);
	}
	for (const a of radkyAta(k)) {
		out.push(`    ${a.id} ${pad(a.nazev, 28)} ${num(a.hodnota, 4)} ${num(a.nejhorsi, 4)} ${num(a.prah, 4)}  ${a.hex}${a.stav === 'ok' ? '' : '  !'}`);
	}
	return out;
}

function critLabel(k) {
	if (k.critical == null) return 'nezjištěno';
	return k.critical ? 'ANO' : 'ne';
}

/// Vzorky po pětiminutových úsecích: průměr a špička každé veličiny.
///
/// Den po vzorcích dělal přes milion znaků, což nepřečte člověk ani
/// model. Krátké skoky drží sloupec se špičkou.
const USEK = 300;
function useky(body, cas, hodnoty) {
	const m = new Map();
	for (const b of body) {
		const t = Math.floor(cas(b) / USEK) * USEK;
		let u = m.get(t);
		if (!u) m.set(t, (u = hodnoty.map(() => ({ s: 0, n: 0, max: null }))));
		hodnoty.forEach((h, i) => {
			const v = h(b);
			if (v == null) return;
			u[i].s += v;
			u[i].n += 1;
			u[i].max = Math.max(u[i].max ?? v, v);
		});
	}
	return [...m]
		.sort((a, b) => a[0] - b[0])
		.map(([t, u]) => [t, u.map((x) => ({ avg: x.n ? x.s / x.n : null, max: x.max }))]);
}

/// Kde server stojí, stejně jako na mapě v Network: město ze jména, u
/// velkých sítí jen provozovatel, jinak země z přibalené tabulky.
function misto(adresa, jmeno, cc, letiste) {
	if (!adresa) return 'Drobné přenosy (neurčeno)';
	if (!naInternetu(adresa)) return 'Místní síť';
	const l = letiste[letisteZeJmena(jmeno)];
	if (l) return `${jmenoZeme(l[3])} — ${jmenoMesta(l[2])}`;
	const sit = anycast(adresa);
	if (sit) return `${sit} (servery po celém světě)`;
	return cc ? jmenoZeme(cc) : 'Neznámá poloha';
}

function num(v, n, dec = 0) {
	return (v == null ? '—' : Number(v).toFixed(dec)).padStart(n);
}

/// Posbírá všechno, co jde. Každý dotaz zvlášť v try — když jeden
/// kolektor mlčí (starší služba, chybějící čidlo), zbytek záznamu
/// tím nemá trpět a v souboru se to napíše.
///
/// `devtools`: sekce pro vývojáře je zapnutá. `letiste`: tabulka
/// z mapa-data.json (města serverů).
export async function gatherAll(invoke, onStep = () => {}, { devtools = false, letiste = {} } = {}) {
	const now = Math.floor(Date.now() / 1000);
	const from = now - 24 * 3600;
	const out = { now, from, errors: [], devtools };

	const grab = async (key, label, fn) => {
		onStep(label);
		try {
			out[key] = await fn();
		} catch (e) {
			out[key] = null;
			out.errors.push(`${label}: ${e}`);
		}
	};

	await grab('ident', 'verze', () => invoke('report_ident'));
	await grab('ping', 'služba', () => invoke('ping_daemon'));
	await grab('sysInfo', 'sestava počítače', () => invoke('query_sys_info'));
	await grab('system', 'aktuální metriky', () => invoke('query_system'));
	await grab('selfUsage', 'spotřeba Winsentu', () => invoke('query_self_usage'));
	await grab('health', 'zdraví sběračů', () => invoke('query_collector_health'));
	await grab('hw', 'hardware', () => invoke('query_hardware'));
	await grab('displays', 'obrazovky', () => invoke('query_displays'));
	await grab('drivers', 'ovladače', () => invoke('query_drivers'));
	await grab('security', 'ochrana a oprávnění', () => invoke('query_security'));
	await grab('permTotals', 'čas u oprávnění', () => invoke('query_perm_use_totals', { days: 30 }));
	await grab('users', 'účty', () => invoke('query_users'));
	await grab('conn', 'připojení', () => invoke('query_connection'));
	await grab('net', 'síť podle aplikací', () => invoke('query_network'));
	await grab('netApps', 'přenosy za 24 h', () => invoke('query_net_apps', { from }));
	await grab('netHist', 'průběh přenosů za 24 h', async () => {
		// Pár největších aplikací drží skoro celý objem; ptát se na
		// každou službu zvlášť by pomalý počítač zdrželo.
		const velke = [...(out.netApps ?? [])].sort((a, b) => b.rx + b.tx - a.rx - a.tx).slice(0, 25);
		const r = [];
		for (const a of velke) {
			const h = await invoke('query_net_history', { identityKey: a.identity_key, from, to: now });
			r.push({ app: a.app_name, body: h.body });
		}
		return r;
	});
	await grab('netMista', 'země serverů', async () => {
		const radky = await invoke('query_net_mista', { from });
		const adresy = [...new Set(radky.map((r) => r[1].adresa).filter(naInternetu))];
		const zeme = new Map();
		for (let i = 0; i < adresy.length; i += 2000) {
			const cast = adresy.slice(i, i + 2000);
			const r = await invoke('geo_zeme', { adresy: cast });
			cast.forEach((a, k) => zeme.set(a, r[k]));
		}
		const jmena = new Map((out.netApps ?? []).map((a) => [a.identity_key, a.app_name]));
		// Dál jdou jen místa; adresy a jména serverů tady končí.
		return radky.map(([klic, c]) => ({
			app: jmena.get(klic) ?? '—',
			misto: misto(c.adresa, c.jmeno, zeme.get(c.adresa), letiste),
			adresa: c.adresa,
			rx: c.rx,
			tx: c.tx
		}));
	});
	await grab('top', 'nejnáročnější aplikace za 24 h', async () => {
		const r = [];
		for (const [druh, co, bajty] of TOP) {
			r.push({ co, bajty, ...(await invoke('query_top_history', { druh, from, to: now })) });
		}
		return r;
	});
	await grab('startup', 'po spuštění', () => invoke('query_startup'));
	await grab('apps', 'programy', () => invoke('query_apps'));
	await grab('procs', 'procesy', () => invoke('query_procs'));
	await grab('winsentHist', 'spotřeba Winsentu za 24 h', () => {
		const ja = out.procs?.find((p) => p.app_name === 'Winsent');
		return ja ? invoke('query_app_history', { identityKey: ja.identity_key, from, to: now }) : null;
	});
	await grab('cidla', 'zdroje čidel', () => invoke('query_sensor_sources'));
	if (devtools) {
		// Kontrola verzí je stejná, jakou dělá stránka Dev tools při
		// otevření; hodinu platí z paměti.
		await grab('devKontrola', 'verze vývojářských nástrojů', () =>
			invoke('check_devtool_updates', { force: false })
		);
		if (!out.devKontrola) {
			await grab('devKontrola', 'vývojářské nástroje', () => invoke('query_devtools', { force: false }));
		}
		await grab('devKnihovny', 'globální balíčky', () => invoke('query_dev_libraries', { force: false }));
		await grab('devSystem', 'systémové knihovny', () => invoke('query_dev_system_libs', { force: false }));
		await grab('devHistorie', 'historie vývojářských nástrojů', () => invoke('query_devtool_history'));
		await grab('devProjekty', 'souhrn projektů', () => invoke('query_dev_projects', { force: false }));
	}
	// Z Files jen disky — obsah se do záznamu nedává.
	await grab('volumes', 'disky a svazky', () => invoke('query_volumes'));
	await grab('incidents', 'incidenty', () => invoke('query_incidents', { limit: 500 }));
	await grab('crashes', 'hlášení Windows', () => invoke('query_crash_reports', { limit: 200 }));
	await grab('audit', 'historie zásahů', () => invoke('query_audit', { limit: 500 }));
	await grab('events', 'události za 24 h', () => invoke('query_events', { from, to: now }));
	await grab('sysHist', 'průběh systému za 24 h', () =>
		invoke('query_system_history', { from, to: now })
	);
	await grab('diskHist', 'zatížení disků za 24 h', () =>
		invoke('query_disk_history', { from, to: now })
	);
	return out;
}

// Druhy z query_top_history: [číslo, popis, hodnota je v B/s].
const TOP = [
	[1, 'Procesor', false],
	[2, 'Paměť', false],
	[3, 'Grafika', false],
	[4, 'Disk', true],
	[5, 'Síť', true]
];

export function reportText(d) {
	// Dřív, než začne cokoli psát.
	nastavMasku(d.users, d.ident);

	const L = [];
	const H = (t) => {
		L.push('');
		L.push(SEP);
		L.push(t);
		L.push(SEP);
	};
	const S = (t) => {
		L.push('');
		L.push(t);
		L.push(SUB);
	};

	// ── Hlavička ──
	L.push('WINSENT — ZÁZNAM O STAVU POČÍTAČE');
	L.push(SEP);
	L.push(`Vytvořeno:  ${ts(d.now)}  (unix ${d.now})`);
	if (d.ident?.verze) L.push(`Winsent:    ${d.ident.verze}`);
	// Nadpis „posledních 24 hodin" lhal, když tolik dat neexistuje —
	// čerstvě nainstalovaný nástroj má hodinu, po restartu systému se
	// jede od bootu. Píše se proto skutečně pokryté okno i důvod.
	const oldest = d.sysHist?.length ? d.sysHist[0].ts : null;
	const covered = oldest ? d.now - oldest : 0;
	const boot = d.system?.uptime_s != null ? d.now - d.system.uptime_s : null;
	L.push(`Okno dat:   ${ts(d.from)} .. ${ts(d.now)}  (žádáno 24 hodin)`);
	if (oldest) {
		// Nejdřív jestli okno vůbec je kratší, teprve pak proč. Dřív se
		// porovnávalo jen s bootem, takže stroj běžící tři dny s plnými
		// 24 h dat dostal „omezeno startem systému" — a data opravdu
		// začínající bootem žádné vysvětlení. Rezerva pět minut pokryje
		// minutové kbelíky i službu, která po bootu naběhne se zpožděním.
		const sluzbaOd = d.ping?.uptime_s != null ? d.now - d.ping.uptime_s : null;
		const why = procKratsiOkno(oldest, d.from, boot, sluzbaOd);
		L.push(
			`Skutečně:   ${ts(oldest)} .. ${ts(d.now)}  (${dur(covered)}, ${d.sysHist.length} vzorků)${why}`
		);
	} else {
		L.push('Skutečně:   žádná naměřená historie — služba běží krátce');
	}
	if (boot != null) {
		L.push(`Systém běží od: ${ts(boot)}  (${dur(d.system.uptime_s)})`);
	}
	if (d.ping) {
		// Uptime služby a stáří dat jsou dvě různé věci: data přežijí
		// restart služby, protože bydlí v databázi.
		L.push(
			`Služba:     běží, protokol v${d.ping.protocol_version}, uptime ${dur(d.ping.uptime_s)}` +
				(d.ping.uptime_s < covered ? '  (data jsou starší — přežila restart služby)' : '')
		);
	} else {
		L.push('Služba:     NEBĚŽÍ — živé hodnoty v tomhle záznamu chybí');
	}
	L.push('');
	L.push('CO V ZÁZNAMU ZÁMĚRNĚ NENÍ');
	L.push(SUB);
	L.push('Obsah disku: žádné seznamy souborů a složek, duplicity ani mapy');
	L.push('instalací. Z disků jde do záznamu jen technika — model, zdraví,');
	L.push('teplota, kapacita. Cesty k programům (po spuštění, pády, stránkovací');
	L.push('soubor) zůstávají, jméno profilu a složky v Dokumentech, na Ploše');
	L.push('apod. jsou v nich maskované. U smazaných souborů zůstává jen disk');
	L.push('a přípona. Z vývojářských projektů jen počty, žádná jména.');
	L.push('Servery za posledních 24 hodin jen jako země a objem.');
	L.push('');
	L.push('Identifikující údaje jsou maskované, ne smazané, aby zbytek šel');
	L.push('pořád analyzovat:');
	L.push('  · IP adresy    192.168.1.20 → 192.168.x.x   (vlastní i protistrany)');
	L.push('  · MAC adresa   zůstává jen výrobce karty, zbytek xx:xx:xx');
	L.push('  · Wi-Fi        jména sítí vynechána úplně — v databázích');
	L.push('                 wardrivingu se dají přeložit na adresu domu');
	L.push('  · SID účtu     část pro stroj pryč, RID zůstává (nese význam);');
	L.push('                 SID z Entra (S-1-12-1-…) pryč celý');
	L.push('  · cesty        C:\\Users\\Jméno → C:\\Users\\<uživatel>');
	L.push('  · jména        účty a počítač → <uživatel>, <počítač>');
	L.push('  · servery      jen hlavní doména (cache.google.com → google.com)');
	L.push('  · tajemství    e-maily, hesla a tokeny v příkazech → <skryto>');
	L.push('  · zařízení     u Bluetooth, tiskáren apod. jen druh; svazky bez názvů');
	L.push('');
	L.push('V záznamu naopak ZŮSTÁVAJÍ: jména nainstalovaných a běžících programů,');
	L.push('kdy počítač běžel a domény, ke kterým jsou právě otevřená spojení.');
	L.push('Maskování je automatické: než soubor zveřejníš, projdi si ho.');
	if (d.errors?.length) {
		L.push('');
		L.push('Části, které se nepodařilo přečíst:');
		for (const e of d.errors) L.push(`  · ${e}`);
	}

	// ── Sestava ──
	if (d.sysInfo) {
		const s = d.sysInfo;
		H('SESTAVA POČÍTAČE');
		L.push(
			`CPU:   ${s.cpu_name ?? '—'}  (${s.physical_cores ?? '?'} jader / ${s.logical_cores ?? '?'} vláken, základní takt ${s.cpu_base_mhz ?? '?'} MHz)`
		);
		L.push(`GPU:   ${s.gpu_name ?? '—'}`);
		const mods = s.ram_modules ?? [];
		L.push(`RAM:   ${mods.length} modulů ze ${s.ram_slots ?? '?'} slotů`);
		for (const m of mods) {
			const typ = m.mem_type ? ` ${m.mem_type}` : '';
			const takt = m.clock_mhz ? `takt ${m.clock_mhz} MHz, ` : '';
			// 0 = deska velikost nehlásí (SMBIOS 0xFFFF), ne prázdný slot.
			const vel = m.size_mb ? `${m.size_mb} MB` : 'velikost neznámá';
			L.push(
				`       ${vel}${typ} @ ${m.configured_mts ?? '?'} MT/s (${takt}umí ${m.speed_mts ?? '?'})  slot ${m.slot ?? '?'}  ${m.manufacturer ?? ''} ${m.part_number ?? ''}`
			);
		}
		// Jeden modul ve víceslotové desce = jednokanálový režim, tedy
		// polovina propustnosti paměti. Data pro tenhle závěr v záznamu
		// byla, závěr chyběl.
		if (mods.length === 1 && (s.ram_slots ?? 0) > 1) {
			L.push('       → jeden modul: paměť běží jednokanálově (poloviční propustnost)');
		}
		// Rychlost paměti ve vztahu k tomu, co modul umí.
		//
		// Dřív tu stála věta „buď je vypnuté XMP, nebo deska hlásí takt"
		// u každého modulu, který běžel na polovině štítku — s tím, že se
		// to z dat rozhodnout nedá. Rozhodnout se to dá: starší tabulky
		// SMBIOS mají to pole podle specifikace v MHz a služba ho podle
		// verze přepočítá (`configured_was_clock`). Ta nejistá věta
		// navíc dělala škodu: tenhle záznam čtou lidé i AI, a ti si
		// z ní vybrali první možnost a radili zapnout XMP, které zapnuté
		// bylo. Proto se tu teď píše jasně, co platí.
		for (const m of mods) {
			const kde = m.slot ?? 'modul';
			if (m.configured_was_clock) {
				L.push(
					`       → ${kde}: deska hlásí v poli rychlosti takt ${m.clock_mhz} MHz, ne přenosy. Skutečná rychlost je ${m.configured_mts} MT/s (DDR = dva přenosy za takt). Nástroje, které to pole čtou doslova, ukazují ${m.clock_mhz} — to NENÍ vypnuté XMP.`
				);
			} else if (m.speed_mts && m.configured_mts && m.configured_mts < m.speed_mts) {
				L.push(
					`       → ${kde}: běží na ${m.configured_mts} z ${m.speed_mts} MT/s, které modul podle desky umí — nejspíš je vypnuté XMP/DOCP, nebo je rychlost nastavená ručně níž`
				);
			}
		}
		for (const k of s.disks ?? []) L.push(`Disk:  [${k.index}] ${k.model}`);
	}

	// ── Aktuální metriky ──
	if (d.system) {
		const s = d.system;
		H('AKTUÁLNÍ ZATÍŽENÍ');
		// Živá teplota CPU u zátěže, jako ji má grafika o kus níž — dřív tu
		// byla jen teplota grafiky. Jen když přišla: „— °C" by byl šum
		// (viz HARDWARE). Sekce HARDWARE píše hodnotu z kaskády, obvykle
		// tutéž o pár sekund jinde.
		const cpuTeplota =
			s.cpu_temp_c != null ? `, teplota ${Math.round(s.cpu_temp_c)} °C (PawnIO)` : '';
		L.push(`CPU:        ${(s.cpu_pct ?? 0).toFixed(1)} %${cpuTeplota}`);
		L.push(
			`RAM:        ${s.mem_used_mb} / ${s.mem_total_mb} MB (${(((s.mem_used_mb ?? 0) / (s.mem_total_mb || 1)) * 100).toFixed(1)} %)`
		);
		L.push(`GPU:        ${s.gpu_pct != null ? s.gpu_pct.toFixed(1) + ' %' : '—'}`);
		if (s.gpu) {
			L.push(
				`GPU detail: teplota ${s.gpu.temp_c != null ? Math.round(s.gpu.temp_c) : '—'} °C, VRAM ${s.gpu.vram_used_mb ?? '—'}/${s.gpu.vram_total_mb ?? '—'} MB, příkon ${s.gpu.power_w != null ? s.gpu.power_w.toFixed(1) : '—'} W, takt ${s.gpu.clock_mhz ?? '—'} MHz`
			);
		}
		L.push(`Síť:        ↓ ${s.net_rx_bps ?? 0} B/s   ↑ ${s.net_tx_bps ?? 0} B/s`);
		L.push(
			`Procesů:    ${s.proc_count ?? '—'}   vláken ${s.threads_total ?? '—'}   handlů ${s.handles_total ?? '—'}`
		);
		L.push(`Takt CPU:   ${s.cpu_clock_mhz ?? '—'} / ${s.cpu_clock_max_mhz ?? '—'} MHz`);
		L.push(
			`Uptime:     ${s.uptime_s != null ? dur(s.uptime_s) : '—'}${s.uptime_s != null ? ` (od ${ts(d.now - s.uptime_s)})` : ''}`
		);
		if (s.cores?.length) {
			L.push('');
			L.push('Zátěž jader (%):');
			const per = 8;
			for (let i = 0; i < s.cores.length; i += per) {
				L.push(
					'  ' +
						s.cores
							.slice(i, i + per)
							.map((c, k) => `${String(i + k).padStart(3)}:${num(c, 6, 1)}`)
							.join('  ')
				);
			}
		}
		if (s.disks?.length) {
			L.push('');
			L.push('Disky teď (B/s):    čtení        zápis');
			for (const k of s.disks) {
				L.push(`  disk ${String(k.index).padStart(2)}  ${num(k.r_bps, 12)}  ${num(k.w_bps, 12)}`);
			}
		}
	}

	// ── Hardware ──
	if (d.hw) {
		const h = d.hw;
		H('HARDWARE');
		if (h.board) {
			L.push(
				`Deska:  ${h.board.manufacturer ?? ''} ${h.board.product ?? ''} ${h.board.version ?? ''}`
			);
			L.push(
				`BIOS:   ${h.board.bios_version ?? '?'} z ${h.board.bios_date ?? '?'} (${h.board.bios_vendor ?? '?'})`
			);
			if (h.board.system_product) {
				L.push(`Stroj:  ${h.board.system_manufacturer ?? ''} ${h.board.system_product}`);
			}
		}
		if (h.cpu_thermal) {
			const c = h.cpu_thermal;
			// Teplota se vypisuje, jen když ji někdo opravdu hlásí.
			//
			// Windows teplotu jádra běžně nevydávají; Winsent ji umí přečíst
			// jen přes ovladač PawnIO, který si uživatel nainstaloval sám
			// (nebo ACPI, které desktopy většinou nemají). Řádek „teplota — °C (zdroj nedostupné)"
			// tedy nebyl údaj, jen šum přes celou sekci.
			const teplota =
				c.celsius != null ? `teplota ${Math.round(c.celsius)} °C (zdroj ${c.temp_source}), ` : '';
			// c.throttling je takt pod 95 % maxima při zátěži nad 50 %.
			// Teplo to samo neznamená (napájení, baterie). O brzdění rozhoduje d.system.thermal_throttle
			// (takt pod 70 % maxima při zátěži nad 50 %), stejný příznak,
			// se kterým počítají incidenty.
			const brzdeni = d.system?.thermal_throttle
				? 'ANO — takt pod 70 % maxima při zátěži CPU nad 50 %'
				: !c.throttling
					? 'ne'
					: d.system
						? `ne (takt teď pod maximem při zátěži CPU ${Math.round(d.system.cpu_pct ?? 0)} %)`
						: 'nezjištěno (takt teď pod maximem, zátěž CPU neznámá)';
			L.push(
				`CPU:    ${teplota}takt ${c.clock_mhz ?? '?'} / ${c.max_mhz ?? '?'} MHz, brzdění: ${brzdeni}`
			);
			if (c.celsius == null) {
				L.push(
					'        (teplotu jádra Windows samy nevydávají — Winsent ji umí přečíst přes ovladač PawnIO na procesorech AMD Ryzen a Intel Core 2. generace a novějších; PawnIO nabídne i LibreHardwareMonitor)'
				);
			}
		}
		// Stránkovací soubor: když paměť dojde, tohle se používá místo ní
		// — a je to jeden z hlavních důvodů, proč se počítač zdá pomalý.
		if (h.pagefile?.size_mb) {
			const pf = h.pagefile;
			L.push(
				`Stránkovací soubor: ${clean(pf.path)} — ${pf.used_mb} / ${pf.size_mb} MB využito, špička ${pf.peak_mb} MB`
			);
		}
		if (h.battery) {
			const b = h.battery;
			L.push(
				`Baterie: ${b.percent ?? '—'} %, ${b.charging ? 'nabíjí se' : b.ac_online ? 'ze sítě' : 'z baterie'}, opotřebení ${b.wear_pct != null ? Math.round(b.wear_pct) + ' %' : '—'}, kapacita ${b.full_mwh ?? '—'}/${b.design_mwh ?? '—'} mWh, cyklů ${b.cycles ?? '—'}`
			);
		}
		S('Fyzické disky (SMART)');
		L.push('(pomlčka znamená „disk to nehlásí", ne „v pořádku")');
		L.push('  # model                                    tepl.  opotř.  rezerva  provoz h  kritické');
		for (const k of h.disks ?? []) {
			L.push(
				`  ${String(k.index).padStart(1)} ${pad(k.model, 40)} ${num(k.temp_c, 5)}  ${num(k.used_pct, 5)}  ${num(k.spare_pct, 7)}  ${num(k.power_on_hours, 8)}  ${critLabel(k)}`
			);
		}
		S('Svazky');
		L.push('  písm.  fs      volno / celkem');
		for (const v of h.volumes ?? []) {
			L.push(
				`  ${pad(v.letter + ':', 6)} ${pad(v.fs, 7)} ${gb(v.free_bytes)} / ${gb(v.total_bytes)}`
			);
		}
		const bad = (h.devices ?? []).filter((x) => x.problem_code);
		S(`Zařízení (${(h.devices ?? []).length}, z toho s problémem ${bad.length})`);
		const zar = jmenaZarizeni(h.devices ?? []);
		for (const x of bad) {
			L.push(
				`  PROBLÉM ${x.problem_code}  ${zar.jmeno(x, x.name)}  [${x.class}]  ${zar.skryt(x) ? '' : (x.hardware_id ?? '')}`
			);
		}
		L.push('');
		// Sto padesát bezproblémových zařízení po dvou řádcích tvořilo
		// většinu délky celého souboru a čtenáři nedalo nic. Vypisují se
		// tedy po třídách a jmenovitě jen to, co má vlastní ovladač
		// třetí strany — u zbytku stačí počet.
		const ok = (h.devices ?? []).filter((x) => !x.problem_code);
		const byClass = new Map();
		for (const x of ok) {
			const k = x.class_desc || x.class || '(bez třídy)';
			if (!byClass.has(k)) byClass.set(k, []);
			byClass.get(k).push(x);
		}
		L.push('Bezproblémová zařízení po třídách (jmenovitě jen ta s vlastním ovladačem):');
		for (const k of [...byClass.keys()].sort((a, b) => a.localeCompare(b, 'cs'))) {
			const items = byClass.get(k);
			const named = items.filter((x) => x.driver_version && !isMicrosoftDriver(x));
			L.push(`  ${pad(k, 34)} ${String(items.length).padStart(3)}`);
			for (const x of named) {
				L.push(
					`      ${pad(zar.jmeno(x, x.group_name || x.name), 42)} ${pad(x.manufacturer, 22)} ${pad(x.driver_version, 18)} ${x.driver_date ?? ''}`
				);
			}
		}
	}

	if (d.displays?.length) {
		S('Obrazovky');
		for (const x of d.displays) {
			L.push(
				`  ${pad(x.monitor || '(bez názvu)', 30)} ${x.width}x${x.height} @ ${x.refresh_hz} Hz  ${x.primary ? '[hlavní] ' : ''}${x.adapter}`
			);
		}
	}

	// ── Disky z Files (JEN technika, žádný obsah) ──
	if (d.volumes) {
		H('DISKY — KAPACITA A ZDRAVÍ');
		L.push('(ze sekce Disks & Files se do záznamu bere jen tohle; obsah disku ne)');
		L.push('');
		for (const v of d.volumes.volumes ?? []) {
			const used = v.total_bytes ? ((v.total_bytes - v.free_bytes) / v.total_bytes) * 100 : 0;
			L.push(
				`  ${pad(v.letter + ':', 5)} ${pad(v.fs, 7)} obsazeno ${used.toFixed(1)} %  volno ${gb(v.free_bytes)} z ${gb(v.total_bytes)}  fyzický disk ${v.disk_index ?? '—'}`
			);
		}
		L.push('');
		for (const k of d.volumes.health ?? []) {
			for (const r of radekDisku(k)) L.push(r);
		}
	}

	// ── Ovladače ──
	if (d.drivers?.drivers?.length) {
		const list = d.drivers.drivers;
		const zar = jmenaZarizeni(list);
		H(`OVLADAČE (${list.length})`);
		L.push('  zařízení                                 dodavatel                  verze              datum');
		for (const x of list) {
			L.push(
				`  ${pad(zar.jmeno(x, x.device), 40)} ${pad(x.provider, 26)} ${pad(x.version, 18)} ${pad(x.date, 12)}${x.third_party ? ' [od výrobce]' : ''}${x.problem_code ? `  PROBLÉM ${x.problem_code}` : ''}`
			);
		}
	}

	// ── Bezpečnost ──
	if (d.security) {
		const p = d.security.protection ?? {};
		// Nejzákladnější údaj o stroji v záznamu dosud vůbec nebyl:
		// bez verze a sestavení se nedá posoudit ani to, jestli je
		// systém po podpoře, ani jestli chybějící funkce chybí právem.
		const o = p.os;
		if (o?.build) {
			H('SYSTÉM');
			L.push(
				`Windows:    ${o.product}${o.display_version ? ' ' + o.display_version : ''} ${o.arch}, sestavení ${o.build}.${o.ubr}`
			);
			L.push(`Nainstalován: ${o.install_ts ? ts(o.install_ts) : '—'}`);
			// Údaje pro tenhle závěr v záznamu byly, závěr chyběl —
			// a přitom je to ze všeho nejdůležitější: systém po konci
			// podpory nedostává bezpečnostní záplaty, takže všechno
			// ostatní v sekci ochrany je tím podmíněné.
			const podpora = konecPodpory(o);
			if (podpora) L.push(`POZOR:      ${podpora}`);
			// Typ spuštění služby wuauserv se NEPŘEKLÁDÁ na režim
			// aktualizací.
			//
			// Od Windows 10 je wuauserv spouštěná trigerem, takže má
			// Start = 3 i na stroji, kde se všechno instaluje samo —
			// aktualizace řídí Update Orchestrator (UsoSvc), ne ona.
			// Řádek „Aktualizace: služba ručně" tak vylezl prakticky
			// všude a byl to falešný poplach: technik z něj přečte
			// problém, který neexistuje. Jediná hodnota, která opravdu
			// něco znamená, je 4 = zakázáno.
			const zakazano = o.update_service_start === 4 || o.update_disabled_by_policy;
			const duvod = [
				o.update_service_start === 4 ? 'služba wuauserv je zakázaná' : null,
				o.update_disabled_by_policy ? 'zakázáno zásadou (NoAutoUpdate)' : null
			]
				.filter(Boolean)
				.join(', ');
			L.push(`Aktualizace: ${zakazano ? 'VYPNUTÉ — ' + duvod : 'zapnuté'}`);
			L.push(
				`  naposledy hledáno: ${o.update_last_search ? ts(o.update_last_search) : 'nezjištěno'}`
			);
			L.push(
				`  naposledy instalováno: ${o.update_last_install ? ts(o.update_last_install) : 'nezjištěno (novější Windows tenhle záznam nevedou)'}`
			);
		}
		H('OCHRANA SYSTÉMU');
		for (const a of p.av ?? []) {
			const [name, enabled, fresh, leftover] = a;
			L.push(
				`Antivirus:  ${name} — ${leftover ? 'ZBYTEK PO ODINSTALACI (program na disku není)' : enabled ? 'běží' : 'vypnutý'}${leftover ? '' : `, definice ${fresh ? 'aktuální' : 'ZASTARALÉ'}`}`
			);
		}
		if (p.defender) {
			L.push(
				`Defender:   realtime ${p.defender[0] ? 'ano' : 'ne'}, definice staré ${p.defender[1] ?? '—'} d, rychlý sken před ${p.defender[2] ?? '—'} d`
			);
		}
		L.push(
			`Firewall:   doména ${p.fw_domain == null ? '—' : p.fw_domain ? 'ano' : 'NE'}, privátní ${p.fw_private == null ? '—' : p.fw_private ? 'ano' : 'NE'}, veřejná ${p.fw_public == null ? '—' : p.fw_public ? 'ano' : 'NE'}`
		);
		L.push(`Secure Boot: ${p.secure_boot == null ? 'není k dispozici (legacy BIOS)' : p.secure_boot ? 'zapnutý' : 'VYPNUTÝ'}`);
		// Prázdná verze specifikace znamená „čip ve stromu zařízení je,
		// ale WMI o něm mlčí" — typicky bez práv. Tvrdit v takové chvíli
		// „nenalezen" by byl výmysl o hardwaru.
		L.push(
			`TPM:        ${
				p.tpm == null
					? 'nenalezen (žádný čip ve stromu zařízení)'
					: p.tpm[1]
						? `${p.tpm[0] ? 'zapnutý' : 'vypnutý'}, specifikace ${p.tpm[1]}`
						: 'čip je, stav nezjištěn (WMI nic nevrátilo)'
			}`
		);
		L.push(
			`UAC:        ${p.uac_enabled ? 'zapnuté' : 'VYPNUTÉ'}${p.uac_admin_prompt != null ? `, režim výzvy ${p.uac_admin_prompt}` : ''}`
		);
		// Prázdný seznam znamenalo mlčení, takže z něj nešlo poznat,
		// jestli šifrovaný svazek není, nebo jsme se jen nezeptali.
		// Win32_EncryptableVolume nevrátí nic na edicích bez BitLockeru
		// a bez práv správce.
		if ((p.encryption ?? []).length) {
			for (const e of p.encryption) {
				L.push(
					`BitLocker:  ${e[0]} — ${e[1] === 1 ? 'zapnuté' : e[1] === 0 ? 'VYPNUTÉ' : 'neznámé'}`
				);
			}
		} else {
			L.push('BitLocker:  nezjištěno (edice bez BitLockeru, nebo dotaz neprošel)');
		}

		const perms = d.security.permissions ?? [];
		const totals = new Map();
		for (const [app, cap, secs] of d.permTotals ?? []) totals.set(`${cap}|${app}`, secs);
		// Sdruženo po schopnostech stejně jako v UI. Plochý seznam se
		// stovkami řádků nutil čtenáře přebírat kameru z mikrofonu očima
		// a odpověď na „kdo má přístup k mikrofonu" v něm nešla najít.
		S(`Oprávnění aplikací (${perms.length} záznamů)`);
		const CAPS = {
			webcam: 'Kamera',
			microphone: 'Mikrofon',
			location: 'Poloha',
			contacts: 'Kontakty',
			appointments: 'Kalendář',
			email: 'E-mail',
			phoneCall: 'Telefon',
			phoneCallHistory: 'Historie hovorů',
			userNotificationListener: 'Oznámení',
			userDataTasks: 'Úkoly',
			chat: 'Zprávy',
			radios: 'Bluetooth a Wi-Fi',
			bluetoothSync: 'Párování zařízení',
			documentsLibrary: 'Dokumenty',
			picturesLibrary: 'Obrázky',
			videosLibrary: 'Videa',
			broadFileSystemAccess: 'Celý souborový systém',
			activity: 'Historie činnosti',
			humanInterfaceDevice: 'Herní zařízení',
			graphicsCaptureProgrammatic: 'Snímání obrazovky',
			graphicsCaptureWithoutBorder: 'Snímání okna bez rámečku'
		};
		const byCap = new Map();
		for (const x of perms) {
			if (!byCap.has(x.capability)) byCap.set(x.capability, []);
			byCap.get(x.capability).push(x);
		}
		const caps = [...byCap.keys()].sort((a, b) =>
			(CAPS[a] ?? a).localeCompare(CAPS[b] ?? b, 'cs')
		);
		for (const cap of caps) {
			// Uvnitř kategorie napřed to, co se používá teď, pak podle
			// posledního použití — nahoře je vždycky to zajímavé.
			// Sloučit verze téže aplikace do jednoho řádku.
			//
			// ConsentStore klíčuje oprávnění CESTOU k .exe, takže program
			// instalovaný do složky s číslem verze si po každé aktualizaci
			// založí nový záznam a starý nechá ležet. Naměřeno 118 řádků
			// pro jeden Discord a 255 řádků v celé sekci — hlavní důvod,
			// proč byla nečitelná. `group_key` posílá služba právě proto
			// a stránka Zabezpečení podle něj sdružuje už dřív; záznam ho
			// jen ignoroval.
			const skupiny = new Map();
			for (const x of byCap.get(cap)) {
				const k = x.group_key || x.app;
				const t = totals.get(`${x.capability}|${x.app}`) ?? 0;
				const g = skupiny.get(k);
				if (!g) {
					skupiny.set(k, { ...x, verzi: 1, celkem: t });
					continue;
				}
				g.verzi += 1;
				g.celkem += t;
				// Za skupinu mluví ta verze, která ví nejvíc: používá se
				// teď, jinak ta s nejnovějším použitím.
				if (x.in_use && !g.in_use) Object.assign(g, x, { verzi: g.verzi, celkem: g.celkem });
				else if (x.in_use === g.in_use && (x.last_used ?? 0) > (g.last_used ?? 0)) {
					Object.assign(g, x, { verzi: g.verzi, celkem: g.celkem });
				}
			}
			const rows = [...skupiny.values()].sort((a, b) => {
				if (a.in_use !== b.in_use) return a.in_use ? -1 : 1;
				return (b.last_used ?? 0) - (a.last_used ?? 0);
			});
			const live = rows.filter((r) => r.in_use).length;
			const allowed = rows.filter((r) => r.allow).length;
			const verzi = rows.reduce((s, r) => s + r.verzi, 0);
			L.push('');
			L.push(
				`  ${CAPS[cap] ?? cap} (${cap}) — ${rows.length} aplikací, povoleno ${allowed}${live ? `, PRÁVĚ POUŽÍVÁ ${live}` : ''}${verzi > rows.length ? `  [${verzi} záznamů v registru, sloučeno podle aplikace]` : ''}`
			);
			L.push('    stav        používá  naposledy            30 dnů     aplikace');
			for (const x of rows) {
				L.push(
					`    ${pad(x.allow ? 'povoleno' : x.enforced ? 'zablokováno' : 'odepřeno*', 11)} ${pad(x.in_use ? 'ANO' : '', 8)} ${pad(x.last_used ? ts(x.last_used) : '—', 20)} ${pad(dur(x.celkem || null), 10)} ${x.app_name || clean(x.app)}${x.verzi > 1 ? `  (${x.verzi} verzí)` : ''}`
				);
			}
		}
		L.push('');
		L.push('  * u klasických aplikací Windows „odepřeno" tvrdě nevynucují');
	}

	// ── Uživatelé ──
	if (d.users) {
		const u = d.users;
		H('ÚČTY');
		// Jména zůstávají jen vestavěným účtům Windows.
		const jmenoUctu = (n, i) => (VESTAVENE.test(n ?? '') ? n : `účet ${i + 1}`);
		const ja = (u.users ?? []).findIndex(
			(a) => (a.name ?? '').toLowerCase() === (u.current_user ?? '').toLowerCase()
		);
		L.push(`Přihlášený účet: ${ja >= 0 ? jmenoUctu(u.users[ja].name, ja) : '(jméno skryto)'}`);
		L.push(`Skupina správců: ${u.admin_group || '—'}`);
		L.push('');
		L.push('  jméno                    celé jméno               vlastnosti                               poslední přihlášení   přihlášení');
		for (const [i, a] of (u.users ?? []).entries()) {
			const flags = [
				a.admin ? 'správce' : 'běžný',
				a.disabled ? 'zakázaný' : null,
				a.locked ? 'zamčený' : null,
				a.microsoft ? 'účet Microsoft' : null,
				a.password_not_required ? 'heslo nevyžadováno' : null
			]
				.filter(Boolean)
				.join(', ');
			L.push(
				`  ${pad(jmenoUctu(a.name, i), 24)} ${pad(a.full_name ? '(skryto)' : '', 24)} ${pad(flags, 40)} ${pad(a.last_logon ? ts(a.last_logon) : 'nikdy', 21)} ${num(a.logons, 6)}`
			);
		}
		if ((u.foreign_admins ?? []).length) {
			L.push('');
			L.push('Správci, kteří nejsou lokálním účtem (doména, Entra):');
			for (const f of u.foreign_admins) {
				// Jméno tu bývá „FIRMA\\jan.novak" — člověk i zaměstnavatel.
				L.push(`  ${pad('(jméno skryto)', 40)} ${pad(f.kind, 16)} ${clean(f.sid)}`);
			}
		}
	}

	// ── Síť ──
	if (d.conn) {
		const c = d.conn;
		H('PŘIPOJENÍ');
		for (const a of c.adapters ?? []) {
			L.push(
				`  ${pad(a.name, 34)} ${pad(a.kind, 10)} ${a.up ? 'nahoře' : 'dole'}  ${a.link_mbps ? a.link_mbps + ' Mb/s' : ''}  ${a.dhcp ? 'DHCP' : 'statická'}`
			);
			if (a.description) L.push(`      ${a.description}`);
			// Gigabitový řadič běžící na stovce znamená vadný nebo
			// špatně zapojený kabel, případně starý switch. Číslo
			// v záznamu bylo, upozornění chybělo.
			if (a.up && a.link_mbps && a.link_mbps <= 100 && gigabitCapable(a)) {
				L.push(
					`      → linka jede jen ${a.link_mbps} Mb/s, přestože adaptér umí gigabit — obvykle kabel nebo protějšek`
				);
			}
			if (a.mac) L.push(`      MAC ${maskMac(a.mac)}`);
			if ((a.ips ?? []).length) L.push(`      IP: ${maskList(a.ips)}`);
			if ((a.gateways ?? []).length) L.push(`      brána: ${maskList(a.gateways)}`);
			if ((a.dns ?? []).length) {
				L.push(
					`      DNS: ${a.dns.map((x) => maskIp(x) + (anycast(x) ? ` (${anycast(x)})` : '')).join(', ')}`
				);
			}
		}
		// Jméno Wi-Fi sítě se v záznamu neobjeví vůbec. V databázích
		// wardrivingu se dá přeložit na adresu domu — je to nejcitlivější
		// údaj z celého souboru a k diagnostice není potřeba.
		if (c.wifi_connection) {
			const w = c.wifi_connection;
			L.push(
				`  Wi-Fi: připojeno k ${w.secured ? 'zabezpečené' : 'NEZABEZPEČENÉ'} síti (jméno skryto), signál ${w.signal_pct} %`
			);
		}
		if ((c.wifi_networks ?? []).length) {
			const open = c.wifi_networks.filter((w) => !w.secured).length;
			L.push(
				`  V dosahu ${c.wifi_networks.length} sítí (${open} nezabezpečených) — jména skryta`
			);
		}
	}
	if (d.net?.length) {
		S(`Spojení podle aplikací (${d.net.length})`);
		L.push('  aplikace                       procesů  spojení  naslouchá   ↓ B/s     ↑ B/s');
		for (const a of d.net) {
			L.push(
				`  ${pad(a.app_name, 30)} ${num(a.proc_count, 7)} ${num(a.established, 8)} ${num(a.listening, 10)} ${num(a.rx_bps, 9)} ${num(a.tx_bps, 9)}`
			);
			for (const k of a.conns ?? []) {
				// Z jména protistrany jen doména: říká, s jakou SLUŽBOU se
				// mluví. Celé jméno by prozradilo maskovanou adresu.
				L.push(
					`      ${pad(k.proto, 5)} ${pad(maskIp(k.local) + ':' + k.local_port, 22)} → ${pad(maskIp(k.remote) + (k.remote_port ? ':' + k.remote_port : ''), 22)} ${pad(k.state, 12)} ${domena(k.remote_name)}`
				);
			}
		}
	}

	if (d.netApps?.length) {
		const apps = [...d.netApps].sort((a, b) => b.rx + b.tx - a.rx - a.tx);
		const soucet = (k) => apps.reduce((s, a) => s + a[k], 0);
		H(`PŘENOSY ZA 24 HODIN (${apps.length} aplikací)`);
		L.push(`Celkem: ↓ ${objem(soucet('rx'))}   ↑ ${objem(soucet('tx'))}`);
		L.push('');
		L.push('  aplikace                                    přijato     odesláno  naposledy');
		const velke = apps.filter((a) => a.rx + a.tx >= 1e5);
		for (const a of velke) {
			L.push(
				`  ${pad(a.app_name, 38)} ${objem(a.rx).padStart(12)} ${objem(a.tx).padStart(12)}  ${ts(a.last_ts)}`
			);
		}
		if (velke.length < apps.length) {
			L.push(`  (dalších ${apps.length - velke.length} aplikací pod 0,1 MB)`);
		}
	}
	if (d.netHist?.length) {
		const hodiny = new Map();
		for (const { app, body } of d.netHist) {
			for (const [t, rx, tx] of body) {
				const h = Math.floor(t / 3600) * 3600;
				let u = hodiny.get(h);
				if (!u) hodiny.set(h, (u = { rx: 0, tx: 0, apps: new Map() }));
				u.rx += rx;
				u.tx += tx;
				u.apps.set(app, (u.apps.get(app) ?? 0) + rx + tx);
			}
		}
		S(`Přenosy po hodinách (${d.netHist.length} největších aplikací)`);
		L.push('  od                         přijato     odesláno  nejvíc');
		for (const [h, u] of [...hodiny].sort((a, b) => a[0] - b[0])) {
			const kdo = [...u.apps]
				.sort((a, b) => b[1] - a[1])
				.slice(0, 3)
				.filter((x) => x[1] >= 1e5)
				.map(([a, b]) => `${a} ${objem(b)}`)
				.join(', ');
			L.push(`  ${pad(ts(h), 21)} ${objem(u.rx).padStart(12)} ${objem(u.tx).padStart(12)}  ${kdo}`);
		}
	}
	if (d.netMista?.length) {
		const m = new Map();
		for (const r of d.netMista) {
			let u = m.get(r.misto);
			if (!u) m.set(r.misto, (u = { rx: 0, tx: 0, adresy: new Set(), apps: new Map() }));
			u.rx += r.rx;
			u.tx += r.tx;
			if (r.adresa) u.adresy.add(r.adresa);
			u.apps.set(r.app, (u.apps.get(r.app) ?? 0) + r.rx + r.tx);
		}
		S(`Odkud a kam data tekla (${m.size} míst, 24 hodin)`);
		L.push('(země podle tabulky adres, město jen u sítí, které ho mají ve jménu');
		L.push(' serveru; je to umístění serveru, ne tohoto počítače. Sítě po celém');
		L.push(' světě mají jednu adresu všude a odpoví nejbližší pobočka)');
		L.push('  místo                                          přijato     odesláno  serverů  aplikace');
		for (const [kde, u] of [...m].sort((a, b) => b[1].rx + b[1].tx - a[1].rx - a[1].tx)) {
			const kdo = [...u.apps].sort((a, b) => b[1] - a[1]).map((x) => x[0]);
			L.push(
				`  ${pad(kde, 42)} ${objem(u.rx).padStart(11)} ${objem(u.tx).padStart(12)} ${num(u.adresy.size, 8)}  ${kdo.slice(0, 4).join(', ')}${kdo.length > 4 ? ` a ${kdo.length - 4} další` : ''}`
			);
		}
	}

	// ── Po spuštění ──
	if (d.startup?.length) {
		const third = d.startup.filter((x) => !x.system);
		const sys = d.startup.filter((x) => x.system);
		H(`PO SPUŠTĚNÍ (${third.length} třetích stran, ${sys.length} systémových)`);
		L.push('(„start" je nastavený typ spuštění, „běží" je stav právě teď —');
		L.push(' u služeb to nejsou totéž: automatická služba může být zastavená)');
		L.push('');
		L.push('  zdroj          start    běží     položka');
		for (const x of third) {
			L.push(`  ${pad(x.source, 14)} ${pad(startLabel(x), 8)} ${pad(runLabel(x), 8)} ${clean(x.name)}`);
			L.push(`      ${clean(x.command)}`);
		}
		L.push('');
		L.push('Systémové položky (jen výčet, přepnout je Winsent nedovolí):');
		for (const x of sys) {
			L.push(
				`  ${pad(x.source, 14)} ${pad(startLabel(x), 8)} ${pad(runLabel(x), 8)} ${clean(x.name)} — ${x.system_reason ?? ''}`
			);
		}
	}

	// ── Programy (bez cest) ──
	if (d.apps?.length) {
		H(`NAINSTALOVANÉ PROGRAMY (${d.apps.length})`);
		L.push('(bez instalačních cest — mapa souborů do záznamu nepatří)');
		L.push('');
		L.push('  název                                    vydavatel                  verze          instalováno');
		for (const a of d.apps) {
			L.push(
				`  ${pad(a.display_name, 40)} ${pad(a.publisher, 26)} ${pad(a.version, 14)} ${pad(day(a.install_ts), 11)}${a.missing_install ? ' [instalace chybí na disku]' : ''}`
			);
		}
	}

	// ── Vývojářské nástroje ──
	if (d.devtools) {
		H('VÝVOJÁŘSKÉ NÁSTROJE');
		const nastroje = d.devKontrola?.tools ?? [];
		L.push('(* = tuhle instalaci spustí terminál)');
		L.push('');
		L.push('    nástroj                 verze                stav                           zdroj');
		for (const t of nastroje) {
			for (const i of t.installs ?? []) {
				const u = i.update;
				const stav = i.problem
					? 'ROZBITÉ'
					: !u
						? 'neověřeno'
						: u.latest == null
							? 'nejnovější nezjištěna'
							: u.outdated
								? `ZASTARALÉ, je ${u.latest}`
								: 'aktuální';
				L.push(
					`  ${i.active ? '*' : ' '} ${pad(t.name, 23)} ${pad(i.version ?? '—', 20)} ${pad(stav, 30)} ${i.source ?? '—'}`
				);
				L.push(`      ${kratkaCesta(i.path)}${i.path_pos ? `  (PATH, pořadí ${i.path_pos})` : ''}`);
				if (i.problem) L.push(`      → ${kratkaCesta(i.problem)}`);
			}
		}
		if (!nastroje.length) L.push('  žádné nenalezené');
		const spravci = (d.devKnihovny?.managers ?? []).filter((m) => m.packages?.length || m.error);
		if (spravci.length) {
			S('Globální balíčky');
			for (const m of spravci) {
				L.push(`  ${m.name} (${m.packages.length})${m.error ? ` — ${clean(m.error)}` : ''}`);
				// Balíček z místní složky nebo gitu je vlastní práce, jeho
				// jméno ven nepatří.
				const jmena = m.packages.map((b) => {
					const vlastni = m.kind !== 'dotnet' && /git|file:|[\\/]/i.test(b.note ?? '');
					const nova = b.outdated && b.latest ? ` (je ${b.latest})` : '';
					return `${vlastni ? '(vlastní balíček)' : b.name} ${b.version ?? '—'}${nova}`;
				});
				for (let i = 0; i < jmena.length; i += 4) L.push(`      ${jmena.slice(i, i + 4).join(', ')}`);
			}
		}
		const kategorie = d.devSystem?.categories ?? [];
		if (kategorie.length) {
			S('Systémové knihovny');
			for (const k of kategorie) {
				L.push(`  ${k.name}`);
				for (const p of k.items ?? []) {
					const v = (p.entries ?? []).map((e) =>
						[e.arch, e.version, e.note ? `(${clean(e.note)})` : null].filter(Boolean).join(' ')
					);
					L.push(`      ${pad(p.name, 46)} ${v.length ? v.join(', ') : 'není'}`);
				}
			}
		}
		const projekty = d.devProjekty?.projects;
		if (projekty) {
			const pocty = {};
			for (const p of projekty) for (const s of p.stacks ?? []) pocty[s] = (pocty[s] ?? 0) + 1;
			const git = projekty.filter((p) => p.git);
			S(`Projekty (${projekty.length}, jména skrytá)`);
			L.push(
				`  podle typu: ${
					Object.entries(pocty)
						.sort((a, b) => b[1] - a[1])
						.map(([k, n]) => `${k} ${n}`)
						.join(', ') || '—'
				}`
			);
			L.push(
				`  v gitu: ${git.length}, z toho s neuloženými změnami ${git.filter((p) => p.git.dirty).length}, neodeslanými commity ${git.filter((p) => p.git.ahead).length}, nečitelných ${git.filter((p) => p.git.error).length}`
			);
		}
		if (d.devHistorie?.length) {
			const AKCE = {
				update: 'aktualizace',
				update_all: 'aktualizace všeho',
				uninstall: 'odinstalace',
				cleanup: 'úklid',
				command: 'příkaz'
			};
			S(`Spuštěné akce (${d.devHistorie.length})`);
			for (const z of d.devHistorie) {
				// „projekt winsent" i příkazy nad projektem bez jména.
				const co = z.druh === 'command' || /^projekt/i.test(z.nazev) ? '(projekt)' : clean(z.nazev);
				L.push(
					`  ${pad(ts(z.ts), 21)} ${pad(AKCE[z.druh] ?? z.druh, 18)} ${pad(co, 34)} ${z.vysledek}${z.kod ? ` (kód ${z.kod}${z.vyznam ? `, ${clean(z.vyznam)}` : ''})` : ''}`
				);
			}
		}
	}

	// ── Procesy teď ──
	if (d.procs?.length) {
		H(`BĚŽÍCÍ PROCESY (${d.procs.length})`);
		// VRAM hned za GPU% jako v Tasks; pomlčka = čítač VRAM procesu není.
		L.push('   PID  rodič  název                          CPU%    GPU%  VRAM MB    RAM MB   čtení B/s   zápis B/s  vláken  aplikace');
		const sorted = [...d.procs].sort((a, b) => (b.cpu_pct ?? 0) - (a.cpu_pct ?? 0));
		for (const p of sorted) {
			L.push(
				`${String(p.pid).padStart(6)} ${String(p.parent_pid).padStart(6)}  ${pad(p.name, 30)} ${num(p.cpu_pct, 6, 1)} ${num(p.gpu_pct, 6, 1)} ${num(p.vram_mb, 8)} ${num((p.ws_bytes ?? 0) / 1048576, 9, 0)} ${num(p.disk_r_bps, 11)} ${num(p.disk_w_bps, 11)} ${num(p.threads, 7)}  ${p.app_name ?? ''}`
			);
		}
	}

	// ── Incidenty ──
	H('INCIDENTY');
	if (d.incidents?.length) {
		L.push(`Záznamy Winsentu (${d.incidents.length}):`);
		for (const i of d.incidents) {
			L.push(`  ${ts(i.ts)}  ${pad(i.kind, 12)} viník: ${i.culprit ?? '—'}`);
			// U pádu se čte hlavně kód, a ten byl v surovém JSONu jen
			// desítkově — tedy jako nepoužitelné záporné číslo.
			const dd = parseJson(i.detail);
			if (dd?.exit_code != null) {
				const hex = dd.exit_hex ?? '0x' + (dd.exit_code >>> 0).toString(16).toUpperCase().padStart(8, '0');
				L.push(`      kód ${hex}${dd.meaning ? ` — ${dd.meaning}` : ''}`);
			}
			if (i.detail) L.push(`      ${clean(i.detail)}`);
		}
	} else {
		L.push('Záznamy Winsentu: žádné.');
	}
	if (d.crashes?.length) {
		L.push('');
		L.push(`Hlášení o pádech z protokolu Windows (${d.crashes.length}):`);
		for (const c of d.crashes) {
			L.push(`  ${ts(c.ts)}  ${c.app}${c.repeats > 1 ? `  (${c.repeats}x)` : ''}`);
			if (c.summary) L.push(`      ${clean(c.summary)}`);
			if (c.detail) L.push(`      ${clean(c.detail)}`);
		}
	}

	// ── Události a zásahy za 24 h ──
	if (d.events?.length) {
		H(`UDÁLOSTI ZA POSLEDNÍCH 24 HODIN (${d.events.length})`);
		for (const e of d.events) {
			L.push(`  ${ts(e.ts)}  ${pad(e.kind, 16)} ${e.pid != null ? 'pid ' + e.pid : ''}  ${clean(e.detail)}`);
		}
	}
	if (d.audit?.length) {
		// Sondy z bran (test_op, test_toggle, check_proc) vypadají
		// v seznamu jako zásahy uživatele, přestože jsou to zkoušky
		// validační vrstvy, které se schválně nikdy neprovedou.
		// Z 406 záznamů jich byla značná část a analýza se v nich topila.
		const PROBES = new Set(['test_op', 'test_toggle', 'check_proc']);
		const real = d.audit.filter((a) => !PROBES.has(a.action));
		const probes = d.audit.length - real.length;
		// Co uživatel mazal, jsou jména jeho souborů.
		const BEZ_SOUBORU = new Set(['startup_toggle', 'uninstall', 'purge_ghost', 'kill']);
		const cil = (a) => (BEZ_SOUBORU.has(a.action) ? clean : kratkaCesta);
		H(`ZÁSAHY DO SYSTÉMU (${real.length})`);
		if (probes) {
			L.push(`(skryto ${probes} zkušebních volání z vlastních kontrol — nic neprovádějí)`);
		}
		L.push('(verdikt „deny" znamená, že se akce neprovedla vůbec)');
		L.push('');
		L.push('  kdy                   akce            třída  verdikt  výsledek  cíl');
		for (const a of real) {
			L.push(
				`  ${pad(ts(a.ts), 21)} ${pad(a.action, 15)} ${pad(a.class, 6)} ${pad(a.verdict, 8)} ${pad(a.outcome ?? '', 9)} ${cil(a)(a.target)}`
			);
			if (a.deny_reason) L.push(`      důvod odmítnutí: ${cil(a)(a.deny_reason)}`);
		}
	}

	// ── Zdraví sběračů a spotřeba ──
	if (d.health) {
		H('ZDRAVÍ SBĚRAČŮ');
		const h = d.health;
		L.push(`  procesů ve vzorku: ${h.proc_count}`);
		L.push(`  poslední vzorek:   ${ts(h.last_sample_ts)}`);
		L.push(`  uptime služby:     ${h.uptime_s} s`);
		L.push(`  protokol o běhu:   ${clean(h.log_path)}`);
		if ((h.degraded ?? []).length) {
			L.push('  omezené sběrače:');
			for (const [what, why] of h.degraded) L.push(`      ${pad(what, 24)} ${why}`);
		} else {
			L.push('  omezené sběrače:   žádné');
		}
	}
	if (d.selfUsage) {
		L.push('');
		L.push(
			`Spotřeba Winsentu: CPU ${d.selfUsage.cpu_pct?.toFixed(2)} %, RAM ${Math.round((d.selfUsage.ws_bytes ?? 0) / 1048576)} MB, databáze ${Math.round((d.selfUsage.db_bytes ?? 0) / 1048576)} MB`
		);
	}

	if (d.winsentHist?.length) {
		const u = (f) => {
			const v = d.winsentHist.map(f);
			return [v.reduce((a, b) => a + b, 0) / v.length, v.reduce((a, b) => Math.max(a, b), 0)];
		};
		const cpu = u((b) => b.cpu_pct);
		const ram = u((b) => b.ws_bytes / 1048576);
		L.push(
			`Winsent za 24 hodin: CPU průměr ${cpu[0].toFixed(2)} %, špička ${cpu[1].toFixed(1)} %; RAM průměr ${ram[0].toFixed(0)} MB, špička ${ram[1].toFixed(0)} MB (okno i služba dohromady)`
		);
	}
	if (d.cidla) {
		L.push(
			`Ovladač čidel PawnIO: ${d.cidla.pawnio_installed ? `nainstalovaný ${d.cidla.pawnio_version ?? ''}` : 'není'}`
		);
	}

	// ── Nejnáročnější aplikace ──
	if (d.top?.some((t) => t.body?.length)) {
		H('NEJNÁROČNĚJŠÍ APLIKACE ZA 24 HODIN');
		L.push('(po deseti sekundách se zapisuje, kdo bral nejvíc; podíl = jak velkou');
		L.push(' část toho času byla aplikace první)');
		for (const t of d.top) {
			if (!t.body?.length) continue;
			const m = new Map();
			for (const [, i, v] of t.body) {
				const u = m.get(i) ?? { n: 0, s: 0, max: 0 };
				u.n += 1;
				u.s += v;
				u.max = Math.max(u.max, v);
				m.set(i, u);
			}
			const hod = (v) => (t.bajty ? `${objem(v)}/s` : `${v.toFixed(1)} %`);
			L.push('');
			L.push(`  ${pad(t.co, 36)}  podíl       průměr       špička`);
			for (const [i, u] of [...m].sort((a, b) => b[1].n - a[1].n).slice(0, 8)) {
				L.push(
					`    ${pad(t.aplikace[i]?.[1] ?? '—', 34)} ${num((u.n / t.body.length) * 100, 5)} % ${hod(u.s / u.n).padStart(12)} ${hod(u.max).padStart(12)}`
				);
			}
		}
	}

	// ── Průběh za 24 h ──
	if (d.sysHist?.length) {
		H(`PRŮBĚH SYSTÉMU ZA 24 HODIN (${d.sysHist.length} vzorků)`);
		L.push('Po pěti minutách: průměr / špička.');
		L.push('');
		L.push('  čas                     CPU %          GPU %          RAM MB            ↓ kB/s             ↑ kB/s');
		const kB = (k) => (p) => (p[k] == null ? null : p[k] / 1000);
		for (const [t, [c, g, r, rx, tx]] of useky(d.sysHist, (p) => p.ts, [
			(p) => p.cpu_pct,
			(p) => p.gpu_pct,
			(p) => p.mem_used_mb,
			kB('net_rx_bps'),
			kB('net_tx_bps')
		])) {
			L.push(
				`  ${pad(ts(t), 21)} ${num(c.avg, 5)} /${num(c.max, 4)}   ${num(g.avg, 5)} /${num(g.max, 4)}   ${num(r.avg, 6)} /${num(r.max, 6)}   ${num(rx.avg, 7)} /${num(rx.max, 7)}   ${num(tx.avg, 7)} /${num(tx.max, 7)}`
			);
		}
	}
	if (d.diskHist?.length) {
		H(`ZATÍŽENÍ DISKŮ ZA 24 HODIN (${d.diskHist.length} vzorků)`);
		L.push('Po pěti minutách: průměr / špička. Úseky, kdy disk stál, chybí.');
		for (const disk of [...new Set(d.diskHist.map((x) => x[1]))].sort((a, b) => a - b)) {
			L.push('');
			L.push(`  disk ${disk}                      čtení kB/s            zápis kB/s`);
			for (const [t, [r, w]] of useky(
				d.diskHist.filter((x) => x[1] === disk),
				(x) => x[0],
				[(x) => x[2] / 1000, (x) => x[3] / 1000]
			)) {
				if (!(r.max >= 1 || w.max >= 1)) continue;
				L.push(
					`  ${pad(ts(t), 21)} ${num(r.avg, 8)} /${num(r.max, 8)}   ${num(w.avg, 8)} /${num(w.max, 8)}`
				);
			}
		}
	}

	L.push('');
	L.push(SEP);
	L.push('Vygeneroval Winsent. Všechny údaje pocházejí z tohoto počítače');
	L.push('a nic se nikam neodesílá — co se souborem bude dál, je na tobě.');
	return maska(L.join('\n'));
}
