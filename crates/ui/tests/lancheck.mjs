// Lokální síť, shluky a jména: node crates/ui/tests/lancheck.mjs
import assert from 'node:assert/strict';
import { coToMuzeByt, jmenoZarizeni, kPoznani, karty, krajKarty, rozmisti, stejnaKarta } from '../src/lib/lan.js';

const DRUHY = ['telefon', 'tv', 'domacnost', 'nezname', 'ap', 'repro', 'kamera', 'tiskarna', 'nas'];
const sit = (n) => [
	{ id: 'internet', druh: 'internet', ip: '' },
	{ id: 'b', druh: 'router', brana: true, online: true, ip: '192.168.1.1' },
	{ id: 'j', druh: 'pocitac', ja: true, online: true, ip: '192.168.1.2' },
	...Array.from({ length: n }, (_, i) => ({
		id: `z${i}`,
		druh: DRUHY[(n > 20 ? i * i : i) % DRUHY.length],
		online: i % 5 > 0,
		ip: `192.168.1.${i + 3}`
	}))
];

for (const [w, h] of [
	[310, 517],
	[330, 520],
	[500, 560],
	[900, 700],
	[2000, 1200]
])
	for (const n of [0, 1, 6, 14, 30, 60]) {
		const popis = `${w}×${h}, ${n} zařízení`;
		const { mista, shluky, uroven } = rozmisti(sit(n), w, h);
		// Každé zařízení je právě jednou, ve shluku svého druhu.
		const navic = shluky.reduce((a, s) => a + s.navic, 0);
		assert.equal(shluky.flatMap((s) => s.clenove).length + navic, n, popis);
		if (n <= 6 || (n <= 14 && w >= 500) || w >= 2000) assert.equal(navic, 0, popis);
		assert.equal(new Set(shluky.map((s) => s.druh)).size, shluky.length, popis);
		for (const s of shluky) assert.ok(s.clenove.every((z) => z.druh === s.druh), popis);
		assert.equal(mista.size, 3, popis);
		// Každé má svou kartu uvnitř shluku a karty se nepřekrývají.
		for (const s of shluky) {
			const k = karty(s);
			assert.equal(k.length, s.clenove.length, popis);
			for (const [i, a] of k.entries()) {
				assert.ok(a.x - a.w / 2 >= s.x - s.w / 2 - 0.5 && a.x + a.w / 2 <= s.x + s.w / 2 + 0.5, `${popis}: karta šířka`);
				assert.ok(a.y - a.h / 2 >= s.y - s.h / 2 + 15 && a.y + a.h / 2 <= s.y + s.h / 2 + 0.5, `${popis}: karta výška`);
				for (const b of k.slice(i + 1))
					assert.ok(Math.abs(a.x - b.x) >= a.w + 5 || Math.abs(a.y - b.y) >= a.h + 5, `${popis}: karty přes sebe`);
			}
		}
		// Nic nepřečuhuje a nic se nepřekrývá.
		const hrany = (s) => [s.x - s.w / 2, s.y - s.h / 2, s.x + s.w / 2, s.y + s.h / 2];
		for (const s of shluky) {
			const [a, b, c, d] = hrany(s);
			assert.ok(a >= 0 && b >= 47 && c <= w + 0.5 && d <= h - 33, `${popis}: ${s.druh} mimo okno`);
			for (const [x] of mista.values()) assert.ok(x < a - 5 || x > c + 5, `${popis}: ${s.druh} přes střed`);
		}
		for (const [i, s] of shluky.entries())
			for (const t of shluky.slice(i + 1)) {
				const [a, b, c, d] = hrany(s);
				const [e, f, g, k] = hrany(t);
				assert.ok(a >= g || e >= c || b >= k || f >= d, `${popis}: ${s.druh} a ${t.druh} se překrývají`);
			}
		if (n <= 6 && w >= 500) assert.equal(uroven, 0, popis);
	}

// Než se graf změří, je nulový; nesmí to spadnout.
for (const n of [0, 1, 14, 60]) rozmisti(sit(n), 0, 0);

// Ručně přesunutý shluk zůstane, kam ho uživatel dal.
const s = rozmisti(sit(6), 900, 700, { telefon: [0.8, 0.5] }).shluky.find((x) => x.druh === 'telefon');
assert.deepEqual([s.x, s.y], [720, 350]);
assert.deepEqual(krajKarty({ x: 100, y: 50, w: 40, h: 20 }, [0, 500]), [80, 50]);
assert.deepEqual(krajKarty({ x: 100, y: 50, w: 40, h: 20 }, [100, 0]), [100, 40]);

// Odhad a jména.
assert.ok(kPoznani({ druh: 'nezname' }) && kPoznani({ druh: 'telefon', poznano: 'soukroma' }));
assert.ok(!kPoznani({ druh: 'telefon', poznano: 'ios' }) && !kPoznani({ druh: 'nezname', vlastni: 'Vysavač' }));
assert.ok(!kPoznani({ druh: 'tv', druhVlastni: 'tv', poznano: 'soukroma' }));
assert.equal(jmenoZarizeni({ druh: 'domacnost', poznano: 'krabicka' }), 'Chytrá krabička');
assert.equal(jmenoZarizeni({ druh: 'tv', druhVlastni: 'tv', poznano: 'soukroma' }), 'Televize');
assert.equal(jmenoZarizeni({ druh: 'konzole', vyrobce_hlasi: 'Sony', model: 'PlayStation 5', poznano: 'dotaz' }), 'Sony PlayStation 5');
assert.equal(jmenoZarizeni({ druh: 'tiskarna', vyrobce_hlasi: 'HP', model: 'HP LaserJet' }), 'HP LaserJet');
assert.match(coToMuzeByt({ vyrobce: 'Fantasia Trading' }), /eufy/);
const [a, b, c] = ['02:00:00:00:00:01', '02:00:00:00:00:02', '03:00:00:00:00:02'].map((mac) => ({ id: mac, mac }));
assert.deepEqual(stejnaKarta(a, [a, b, c]), [b]);
console.log('lokální síť: v pořádku');
