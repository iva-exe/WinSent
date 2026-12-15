// Sekce na časové ose: node crates/ui/tests/sekcecheck.mjs
import assert from 'node:assert/strict';
import { hezkyKrok, sestavSekce } from '../src/lib/sekce.js';

const b = (ts, key, sys = 10) => ({ ts, key, name: key.toUpperCase(), sys });
const rada = (od, do_, krok, f) => {
	const v = [];
	for (let t = od; t < do_; t += krok) v.push(f(t));
	return v;
};
const kratce = (s) => s.map((x) => `${x.key}:${x.od}-${x.do}`).join(' ');

assert.equal(hezkyKrok(8.6), 10);
assert.equal(hezkyKrok(1e9), 14400);

// Dvě aplikace po sobě = dvě sekce bez mezery.
let body = rada(1000, 1200, 10, (t) => b(t, t < 1100 ? 'a' : 'b'));
assert.equal(kratce(sestavSekce(body, 1000, 1200, 10)), 'a:1000-1100 b:1100-1200');

// Krátký výkyv se ve větším kroku sloučí, v menším je vidět.
body = rada(1000, 1300, 10, (t) => b(t, t === 1150 ? 'x' : 'a'));
assert.equal(kratce(sestavSekce(body, 1000, 1300, 100)), 'a:1000-1300');
assert.equal(sestavSekce(body, 1000, 1300, 10).length, 3);

// Vyhrává zátěž, ne počet vzorků.
body = [b(1000, 'a', 2), b(1060, 'b', 90), b(1090, 'a', 2)];
assert.equal(sestavSekce(body, 1000, 1100, 100)[0].key, 'b');

// Díra v měření sekci ukončí; bod po minutě ještě navazuje.
body = [...rada(1000, 1200, 60, (t) => b(t, 'a')), ...rada(2000, 2100, 10, (t) => b(t, 'a'))];
const s = sestavSekce(body, 1000, 2100, 10);
assert.equal(s.length, 2);
assert.equal(s[0].do, 1270);

// „Nikdo" sekci ukončí hned a sám žádnou nemá.
body = [b(1000, 'a'), b(1010, '', 0), b(1060, '', 0), b(1070, 'b')];
assert.equal(kratce(sestavSekce(body, 1000, 1080, 10)), 'a:1000-1010 b:1070-1080');

// Okno uprostřed dat: sekce se ořízne na okraje.
body = rada(1000, 2000, 10, (t) => b(t, 'a'));
assert.equal(kratce(sestavSekce(body, 1203, 1307, 30)), 'a:1203-1307');
assert.deepEqual(sestavSekce([], 0, 10, 1), []);
console.log('sekce: v pořádku');
