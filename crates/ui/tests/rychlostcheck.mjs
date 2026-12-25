// Budík měření rychlosti: node crates/ui/tests/rychlostcheck.mjs
import assert from 'node:assert/strict';
import { dilky, fmtMbit, krivka, poloha } from '../src/lib/rychlost.js';

const d = dilky(100);
assert.equal(poloha(0, d), 0);
assert.equal(poloha(-1, d), 0);
assert.equal(poloha(100, d), 0.5);
assert.equal(poloha(1000, d), 1);
assert.equal(poloha(5000, d), 1);
assert.equal(poloha(1000, dilky(2300)), 5 / 8);
for (let v = 1; v < 1000; v++) assert.ok(poloha(v, d) > poloha(v - 1, d));

assert.equal(fmtMbit(94.83), '94,8');
assert.equal(fmtMbit(742.4), '742');
assert.equal(fmtMbit(null), '—');

assert.equal(krivka([5], 100, 20, 10), '');
assert.equal(krivka([0, 10], 100, 20, 11), 'M0.0 19.0L10.0 1.0');
assert.ok(krivka([0, 0, 0], 100, 20, 2).endsWith('L100.0 19.0'));
console.log('rychlost: v pořádku');
