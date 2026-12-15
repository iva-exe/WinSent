// Vyrobí crates/ui/src/lib/mapa-data.json — tvar světa pro mapu v Network.
//
//   node tools/mapa/svet.mjs <složka se staženými daty>
//
// Zdroje, všechny public domain:
//   ne_110m_admin_0_countries.geojson, ne_50m_admin_0_countries.geojson
//     https://github.com/nvkelso/natural-earth-vector
//   airports.csv   https://ourairports.com/data/
//   zone.tab       https://github.com/eggert/tz
import fs from 'node:fs';
import path from 'node:path';
import { promitni } from '../../crates/ui/src/lib/mapa.js';

const slozka = process.argv[2];
const cti = (f) => fs.readFileSync(path.join(slozka, f), 'utf8');
const r1 = (n) => Math.round(n * 10) / 10;
const kod = (p) => (/^[A-Z]{2}$/.test(p.ISO_A2_EH) ? p.ISO_A2_EH : '');

// Obrysy v jednotkách mapy, relativní kroky — kratší zápis.
function cesta(g) {
	const mnoho = g.type === 'Polygon' ? [g.coordinates] : g.coordinates;
	let out = '';
	for (const prstenec of mnoho.flat()) {
		let pred = null;
		let s = '';
		for (const [lon, lat] of prstenec) {
			const b = promitni(lon, Math.max(lat, -89)).map(r1);
			if (!pred) s = `M${b[0]} ${b[1]}`;
			else {
				const d = [r1(b[0] - pred[0]), r1(b[1] - pred[1])];
				if (!d[0] && !d[1]) continue;
				s += `l${d[0]} ${d[1]}`;
			}
			pred = b;
		}
		out += s + 'z';
	}
	return out.replace(/ -/g, '-').replace(/([l -])0\./g, '$1.');
}
const obrysy = JSON.parse(cti('ne_110m_admin_0_countries.geojson'))
	.features.filter((f) => f.properties.ISO_A2_EH !== 'AQ')
	.map((f) => [kod(f.properties), cesta(f.geometry)]);

// Bod země: místo, kam kartograf píše její jméno. 50m vrstva zná i malé.
const stredy = {};
for (const f of JSON.parse(cti('ne_50m_admin_0_countries.geojson')).features) {
	const k = kod(f.properties);
	if (k && !stredy[k]) stredy[k] = [r1(f.properties.LABEL_X), r1(f.properties.LABEL_Y)];
}

// Velká letiště: kód → [lon, lat, město, země].
const letiste = {};
for (const l of cti('airports.csv').split('\n')) {
	const p = [...l.matchAll(/("(?:[^"]|"")*"|[^,]*)(?:,|$)/g)].map((m) => m[1].replace(/^"|"$/g, ''));
	if (p[2] !== 'large_airport' || !/^[A-Z]{3}$/.test(p[13])) continue;
	letiste[p[13]] = [r1(+p[5]), r1(+p[4]), p[10].replace(/ \(.*/, '').split(/[,/]/)[0].trim(), p[8]];
}

// Časová pásma: město → [lon, lat].
const zony = {};
const stupne = (s) => {
	const m = /^([+-])(\d{2,3}?)(\d{2})(\d{2})?$/.exec(s);
	return r1((m[1] === '-' ? -1 : 1) * (+m[2] + +m[3] / 60));
};
for (const l of cti('zone.tab').split('\n')) {
	if (!l || l.startsWith('#')) continue;
	const [, poloha, jmeno] = l.split('\t');
	const [, lat, lon] = /^([+-]\d+)([+-]\d+)$/.exec(poloha);
	zony[jmeno.split('/').at(-1)] = [stupne(lon), stupne(lat)];
}

const cil = path.resolve(import.meta.dirname, '../../crates/ui/src/lib/mapa-data.json');
fs.writeFileSync(cil, JSON.stringify({ obrysy, stredy, letiste, zony }));
console.log(
	`obrysů ${obrysy.length} · zemí ${Object.keys(stredy).length} · letišť ${Object.keys(letiste).length} · pásem ${Object.keys(zony).length} · ${fs.statSync(cil).size} B`
);
console.log('Praha', zony.Prague, 'New_York', zony.New_York, 'PRG', letiste.PRG, 'FRA', letiste.FRA, 'CZ', stredy.CZ, 'US', stredy.US);
