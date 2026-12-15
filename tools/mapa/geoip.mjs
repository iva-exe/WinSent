// Vyrobí crates/ui/src-tauri/data/geoip.bin — zem podle IP adresy.
//
//   node tools/mapa/geoip.mjs <složka se staženými CSV>
//
// Zdroj: https://github.com/sapics/ip-location-db (server-country, PDDL),
// soubory server-country-ipv4-num.csv a server-country-ipv6-num.csv.
// Čte je src/geo.rs; tvar popsaný tady a tam musí zůstat stejný:
//
//   "WSG1" · u8 počet zemí · země po 2 znacích (index 0 = neznámá "--")
//   dvakrát (IPv4, IPv6): u32 LE počet úseků · úseky
//   úsek = varint (začátek − začátek předchozího) · u8 index země
//
// IPv4 v jednotkách /24, IPv6 v /48: jemnější dělení je na mapě stejně
// neviditelné a tabulka by byla násobně větší. Kde je v jednotce víc
// zemí, platí ta, která v ní má nejvíc adres.
import fs from 'node:fs';
import path from 'node:path';

const slozka = process.argv[2];
if (!slozka) throw new Error('chybí složka s CSV');

const zeme = ['--'];
const cislo = new Map([['--', 0]]);
const idx = (cc) => {
	if (!cislo.has(cc)) cislo.set(cc, zeme.push(cc) - 1);
	return cislo.get(cc);
};

/// Řádky CSV → úseky [začátek v jednotkách, index země], sousední stejné
/// spojené, mezery jako země 0.
function useky(soubor, posun) {
	const B = BigInt(posun);
	const CELA = 1n << B;
	const out = [[0, 0]];
	const pridej = (od, z) => {
		const p = out.at(-1);
		if (p[1] === z) return;
		if (p[0] === od) {
			out.pop();
			if (out.length && out.at(-1)[1] === z) return;
		}
		out.push([od, z]);
	};
	// Rozdělaná jednotka, o kterou se dělí víc řádků.
	let jed = -1n;
	let vahy = new Map();
	const zavri = () => {
		if (jed < 0n) return;
		const [z] = [...vahy].sort((a, b) => (b[1] > a[1] ? 1 : -1))[0];
		pridej(Number(jed), z);
		pridej(Number(jed + 1n), 0);
		jed = -1n;
		vahy = new Map();
	};
	const zlomek = (u, n, z) => {
		if (u !== jed) {
			zavri();
			jed = u;
		}
		vahy.set(z, (vahy.get(z) ?? 0n) + n);
	};
	for (const r of fs.readFileSync(path.join(slozka, soubor), 'utf8').split('\n')) {
		const [a, b, cc] = r.trim().split(',');
		if (!/^[A-Z]{2}$/.test(cc ?? '')) continue;
		const z = idx(cc);
		let od = BigInt(a);
		const doo = BigInt(b) + 1n;
		if (od % CELA) {
			const konec = (od / CELA + 1n) * CELA;
			zlomek(od / CELA, (konec < doo ? konec : doo) - od, z);
			od = konec;
		}
		if (od >= doo) continue;
		const cele = doo / CELA;
		if (od / CELA < cele) {
			zavri();
			pridej(Number(od / CELA), z);
			pridej(Number(cele), 0);
		}
		if (doo % CELA) zlomek(cele, doo % CELA, z);
	}
	zavri();
	return out;
}

function zakoduj(u) {
	const b = [];
	let pred = 0;
	for (const [od, z] of u) {
		let d = od - pred;
		pred = od;
		while (d >= 128) {
			b.push((d % 128) + 128);
			d = Math.floor(d / 128);
		}
		b.push(d, z);
	}
	const n = Buffer.alloc(4);
	n.writeUInt32LE(u.length);
	return Buffer.concat([n, Buffer.from(b)]);
}

const v4 = useky('server-country-ipv4-num.csv', 8);
const v6 = useky('server-country-ipv6-num.csv', 80);
if (zeme.length > 255) throw new Error('zemí je víc, než se vejde do bajtu');
const cil = path.resolve(import.meta.dirname, '../../crates/ui/src-tauri/data/geoip.bin');
fs.mkdirSync(path.dirname(cil), { recursive: true });
const c4 = zakoduj(v4);
const c6 = zakoduj(v6);
fs.writeFileSync(
	cil,
	Buffer.concat([Buffer.from('WSG1'), Buffer.from([zeme.length]), Buffer.from(zeme.join('')), c4, c6])
);
console.log(`zemí ${zeme.length - 1} · IPv4 ${v4.length} úseků ${c4.length} B · IPv6 ${v6.length} úseků ${c6.length} B`);
