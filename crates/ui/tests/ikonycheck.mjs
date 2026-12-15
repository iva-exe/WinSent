// Brána: žádný řádek bez ikony a žádná podvržená ikona značky.
//
//   node crates/ui/tests/ikonycheck.mjs
//
// Hlídá tři věci:
//   1. mapa systémových procesů (lib/ikonyzaloha.js) dává ikony jen
//      systémovým identitám a každé jméno umí ZalozniIkona nakreslit,
//   2. pomocné funkce pro cestu z příkazu (záloha u položek po startu),
//   3. přibalené SVG ve static/appikony jsou čisté (žádný skript, žádné
//      odkazy ven) a malé — zobrazují se jen přes <img>, ale i tak.

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import {
	ikonaProcesu,
	ikonaProcesuProKlic,
	posledniIkonaProcesu,
	systemovyKlic,
	vsechnaJmena,
	cestaZPrikazu,
	plnaCesta
} from '../src/lib/ikonyzaloha.js';

const koren = path.dirname(fileURLToPath(import.meta.url));
let chyby = 0;
function ocekavej(popis, dostal, chci) {
	if (JSON.stringify(dostal) !== JSON.stringify(chci)) {
		console.log(`CHYBA ${popis}: dostal ${JSON.stringify(dostal)}, čekal ${JSON.stringify(chci)}`);
		chyby++;
	}
}

// ── 1. Systémové procesy ──
ocekavej('System', ikonaProcesu('System'), 'cpu');
ocekavej('Registry', ikonaProcesu('Registry'), 'database');
ocekavej('Memory Compression', ikonaProcesu('Memory Compression'), 'memory');
ocekavej('svchost', ikonaProcesu('svchost.exe'), 'sluzba');
ocekavej('SVCHOST velkými', ikonaProcesu('SVCHOST.EXE'), 'sluzba');
ocekavej('lsass', ikonaProcesu('lsass.exe'), 'klic');
ocekavej('csrss', ikonaProcesu('csrss.exe'), 'shield');
ocekavej('dwm', ikonaProcesu('dwm.exe'), 'monitor');
ocekavej('audiodg', ikonaProcesu('audiodg.exe'), 'zvuk');
ocekavej('spoolsv', ikonaProcesu('spoolsv.exe'), 'tisk');
ocekavej('SearchHost', ikonaProcesu('SearchHost.exe'), 'hledat');
ocekavej('MsMpEng', ikonaProcesu('MsMpEng.exe'), 'stit');
ocekavej('WmiPrvSE', ikonaProcesu('WmiPrvSE.exe'), 'aktivita');
ocekavej('conhost', ikonaProcesu('conhost.exe'), 'terminal');
ocekavej('fontdrvhost', ikonaProcesu('fontdrvhost.exe'), 'pismo');
ocekavej('ctfmon', ikonaProcesu('ctfmon.exe'), 'klavesnice');
ocekavej('RuntimeBroker', ikonaProcesu('RuntimeBroker.exe'), 'boxy');
// Průzkumník má vlastní ikonu — v mapě být nesmí, jinak by ji přebil.
ocekavej('explorer', ikonaProcesu('explorer.exe'), null);
ocekavej('neznámý', ikonaProcesu('discord.exe'), null);
ocekavej('prázdné', ikonaProcesu(''), null);

// Mapa jen pro systémové identity: lsass.exe ze Stažených (sig:/path:)
// štít nedostane.
ocekavej('os: klíč', ikonaProcesuProKlic('lsass.exe', 'os:windows'), 'klic');
ocekavej('name: klíč', ikonaProcesuProKlic('System', 'name:system'), 'cpu');
ocekavej('path: klíč', ikonaProcesuProKlic('lsass.exe', 'path:c:\\users\\x\\downloads'), null);
ocekavej('sig: klíč', ikonaProcesuProKlic('svchost.exe', 'sig:evil s.r.o.'), null);
ocekavej('app: klíč', ikonaProcesuProKlic('dwm.exe', 'app:neco'), null);
ocekavej('systemovyKlic os', systemovyKlic('os:windows'), true);
ocekavej('systemovyKlic app', systemovyKlic('app:discord'), false);
// Řádek bez identity (historie) o původu nic neví — žádný štít.
ocekavej('systemovyKlic prázdný', systemovyKlic(''), false);
ocekavej('systemovyKlic null', systemovyKlic(null), false);
ocekavej('bez klíče lsass', ikonaProcesuProKlic('lsass.exe', null), null);
ocekavej('poslední bez klíče', posledniIkonaProcesu(null), null);
ocekavej('poslední name:', posledniIkonaProcesu('name:secure system'), 'cpu');
ocekavej('poslední app:', posledniIkonaProcesu('app:discord'), null);

// Každé jméno musí ZalozniIkona znát (jinak by kreslila krabičku
// místo zamýšlené ikony).
const zi = fs.readFileSync(path.join(koren, '../src/lib/ZalozniIkona.svelte'), 'utf8');
const blok = zi.match(/export const IKONY = \{([\s\S]*?)\};/);
const umi = new Set([...(blok?.[1] ?? '').matchAll(/^\s*([a-z]+):/gm)].map((m) => m[1]));
for (const j of vsechnaJmena()) {
	if (!umi.has(j)) {
		console.log(`CHYBA ZalozniIkona nezná jméno „${j}"`);
		chyby++;
	}
}

// ── 2. Cesta z příkazu ──
ocekavej('uvozovky', cestaZPrikazu('"C:\\Program Files\\App\\app.exe" --tray'), 'C:\\Program Files\\App\\app.exe');
ocekavej('bez uvozovek', cestaZPrikazu('C:\\Tools\\x.exe /min'), 'C:\\Tools\\x.exe');
ocekavej('bez exe', cestaZPrikazu('rundll32 shell32.dll,Control_RunDLL'), null);
ocekavej('plná cesta', plnaCesta('C:\\Tools\\x.exe'), 'C:\\Tools\\x.exe');
ocekavej('s proměnnou', plnaCesta('%ProgramFiles%\\x.exe'), '');
ocekavej('relativní', plnaCesta('x.exe'), '');
// UNC ne: už test existence by se přihlašoval k serveru.
ocekavej('UNC', plnaCesta('\\\\host\\share\\a.exe'), '');
ocekavej('zařízení', plnaCesta('\\\\?\\C:\\a.exe'), '');
ocekavej('null', plnaCesta(cestaZPrikazu('')), '');

// ── 3. Přibalené ikony ──
const dir = path.join(koren, '../static/appikony');
const svg = fs.readdirSync(dir).filter((f) => f.endsWith('.svg'));
let bajtu = 0;
const ZAKAZANE =
	/<script|foreignObject|\son[a-z]+\s*=|javascript:|<iframe|<embed|<object|<image|@import|(?:xlink:)?href\s*=\s*["'](?!#)|url\(\s*['"]?(?!#)|<!ENTITY/i;
for (const f of svg) {
	const s = fs.readFileSync(path.join(dir, f), 'utf8');
	bajtu += Buffer.byteLength(s);
	if (!/^[a-z0-9-]+\.svg$/.test(f)) {
		console.log(`CHYBA jméno souboru ${f}`);
		chyby++;
	}
	if (!s.startsWith('<svg') || !s.trimEnd().endsWith('</svg>')) {
		console.log(`CHYBA ${f} není samostatné SVG`);
		chyby++;
	}
	if (ZAKAZANE.test(s)) {
		console.log(`CHYBA ${f} obsahuje zakázaný obsah`);
		chyby++;
	}
	if (s.length > 20_000) {
		console.log(`CHYBA ${f} je moc velký (${s.length} B)`);
		chyby++;
	}
}
if (bajtu > 1_000_000) {
	console.log(`CHYBA ikony mají dohromady ${bajtu} B (strop 1 MB)`);
	chyby++;
}
for (const f of ['LICENSE', 'NOTICE']) {
	if (!fs.existsSync(path.join(dir, f))) {
		console.log(`CHYBA chybí static/appikony/${f}`);
		chyby++;
	}
}

console.log(`ikony: ${svg.length} SVG, ${bajtu} B; chyb: ${chyby}`);
process.exit(chyby ? 1 : 0);
