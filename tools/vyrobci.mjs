// Výrobci síťových karet pro Network → Lokální síť.
//
// Vstup: https://standards-oui.ieee.org/oui/oui.csv (oficiální registr
// IEEE). Použití: node tools/vyrobci.mjs oui.csv
// Výstup: crates/ui/src-tauri/data/vyrobci.bin
//
//   "WSV1" · u32 délka jmen · jména oddělená \n · u32 počet záznamů
//   · záznamy seřazené podle předpony: krok (varint), index jména (varint)
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const radky = fs.readFileSync(process.argv[2], 'utf8').split(/\r?\n/).slice(1);
const PRAVNI =
	/[\s,.]+(?:co\.?,?\s*ltd|co\.?|inc|incorporated|ltd|limited|llc|l\.l\.c|corp|corporation|company|gmbh(?:\s*&\s*co\.?\s*kg)?|ag|s\.?a\.?s?|s\.?r\.?l|s\.?p\.?a|b\.?v|a\/s|oy|ab|kg|plc|pty|pte|s\.?r\.?o|a\.?s|k\.?k|n\.?v|international|technologies|technology)\.?$/i;
function zkrat(j) {
	let s = j.replace(/\s+/g, ' ').replace(/\s*\(.*?\)\s*/g, ' ').trim();
	for (let p; p !== s; ) {
		p = s;
		const k = s.replace(PRAVNI, '').replace(/[\s,.]+$/, '');
		if (k.length >= 2) s = k;
	}
	// KŘIČÍCÍ jména: „TP-LINK" nechat, „HUAWEI TECHNOLOGIES" už zkrácené.
	return s.slice(0, 32).trim();
}
const pary = [];
for (const r of radky) {
	const m = /^MA-L,([0-9A-F]{6}),(?:"((?:[^"]|"")*)"|([^,]*)),/.exec(r);
	if (!m) continue;
	const jmeno = zkrat((m[2] ?? m[3]).replace(/""/g, '"'));
	// Bloky dál rozdělené menším výrobcům nic neříkají.
	if (!jmeno || /^(IEEE Registration|private)/i.test(jmeno)) continue;
	pary.push([parseInt(m[1], 16), jmeno]);
}
pary.sort((a, b) => a[0] - b[0]);
const cetnost = new Map();
for (const [, j] of pary) cetnost.set(j, (cetnost.get(j) ?? 0) + 1);
const jmena = [...cetnost].sort((a, b) => b[1] - a[1] || (a[0] < b[0] ? -1 : 1)).map((x) => x[0]);
const index = new Map(jmena.map((j, i) => [j, i]));
const u32 = (n) => [n & 255, (n >> 8) & 255, (n >> 16) & 255, (n >>> 24) & 255];
const varint = (n) => {
	const o = [];
	while (n > 127) {
		o.push((n & 127) | 128);
		n >>>= 7;
	}
	return [...o, n];
};
const text = Buffer.from(jmena.join('\n'));
const telo = [];
let pred = 0;
let pocet = 0;
for (const [p, j] of pary) {
	if (pocet && p === pred) continue;
	telo.push(...varint(p - pred), ...varint(index.get(j)));
	pred = p;
	pocet++;
}
const kam = path.join(path.dirname(fileURLToPath(import.meta.url)), '../crates/ui/src-tauri/data/vyrobci.bin');
const out = Buffer.concat([Buffer.from('WSV1'), Buffer.from(u32(text.length)), text, Buffer.from(u32(pocet)), Buffer.from(telo)]);
fs.writeFileSync(kam, out);
console.log(`${pocet} předpon, ${jmena.length} výrobců, ${(out.length / 1024).toFixed(0)} kB`);
console.log(jmena.slice(0, 60).join(' | '));
