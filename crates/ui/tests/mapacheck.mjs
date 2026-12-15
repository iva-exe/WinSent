// Kontrola mapy v Network: node crates/ui/tests/mapacheck.mjs
import assert from 'node:assert';
import fs from 'node:fs';
import { promitni, letisteZeJmena, anycast, naInternetu, polohaPocitace, vrchol, naOblouku, tecek, SIRKA, VYSKA } from '../src/lib/mapa.js';

const data = JSON.parse(fs.readFileSync(new URL('../src/lib/mapa-data.json', import.meta.url)));

// Projekce: rovník uprostřed šířky, všechno uvnitř výřezu.
assert.equal(promitni(0, 0)[0], SIRKA / 2);
assert.ok(Math.abs(promitni(180, 0)[0] - SIRKA) < 1e-6);
for (const [cc, p] of Object.entries(data.stredy)) {
	if (['AQ', 'GS', 'HM', 'TF'].includes(cc)) continue;
	const [x, y] = promitni(...p);
	assert.ok(x >= 0 && x <= SIRKA && y >= 0 && y <= VYSKA, cc);
}

// Města ze jmen serverů, jen u známých sítí.
for (const [j, k] of [
	['prg03s-in-f1.1e100.net', 'PRG'],
	['fra16s50-in-f14.1e100.net', 'FRA'],
	['par10s38-in-f3.1e100.net', 'CDG'],
	['server-18-66-1-2.vie50.r.cloudfront.net', 'VIE'],
	['server-18-66-1-2.prg50-c1.r.cloudfront.net', 'PRG'],
	['ec2-3-1-1-1.eu-central-1.compute.amazonaws.com', 'FRA'],
	['ec2-3-1-1-1.compute-1.amazonaws.com', 'IAD'],
	['edge-star-mini-shv-01-prg1.facebook.com', 'PRG'],
	['ipv4-c001-prg001-ix.1.oca.nflxvideo.net', 'PRG'],
	['prg01.example.com', null],
	['dns.google', null],
	[null, null]
]) {
	assert.equal(letisteZeJmena(j), k, j);
	if (k) assert.ok(data.letiste[k], `letiště ${k} chybí`);
}

assert.equal(anycast('104.16.5.5'), 'Cloudflare');
assert.equal(anycast('104.32.0.1'), null);
assert.equal(anycast('2606:4700::1111'), 'Cloudflare');
assert.equal(anycast('8.8.8.8'), 'Google DNS');
assert.equal(anycast('142.250.1.1'), null);
for (const a of ['192.168.1.1', '10.0.0.1', '172.20.0.1', '100.64.0.1', '127.0.0.1', '224.0.0.251', 'fe80::1', '::1', 'ff02::1', ''])
	assert.ok(!naInternetu(a), a);
for (const a of ['1.1.1.1', '172.32.0.1', '2a00:1450::1']) assert.ok(naInternetu(a), a);

assert.deepEqual(polohaPocitace(data.zony, 'Europe/Prague'), [14.4, 50.1]);
assert.ok(polohaPocitace(data.zony, 'Asia/Calcutta')[0] > 80);
assert.equal(polohaPocitace(data.zony, 'Nikde/Nic').length, 2);

// Oblouk začíná a končí přesně v bodech a klene se nahoru.
const [a, b] = [[0, 100], [200, 100]];
const c = vrchol(a, b);
assert.deepEqual(naOblouku(a, c, b, 0), a);
assert.deepEqual(naOblouku(a, c, b, 1), b);
assert.ok(c[1] < 100 && vrchol(b, a)[1] < 100);
assert.deepEqual([0, 50, 5e3, 1e12].map(tecek), [0, 1, 3, 7]);

console.log('mapa: v pořádku');
