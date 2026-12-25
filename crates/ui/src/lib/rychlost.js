// Měření rychlosti připojení (Connection): stupnice budíku a křivka.
import { cislo } from './barvy.js';

/// Dílky budíku v Mb/s. Mezi nimi běží ručička rovnoměrně, takže je
/// vidět pohyb na lince o 20 Mb/s i na gigabitu.
const BEZNE = [0, 5, 10, 50, 100, 250, 500, 750, 1000];
const RYCHLE = [0, 10, 50, 100, 500, 1000, 2500, 5000, 10000];

export const dilky = (max) => (max > 1000 ? RYCHLE : BEZNE);

/// Poloha na budíku 0–1.
export function poloha(v, d) {
	if (!(v > 0)) return 0;
	for (let i = 1; i < d.length; i++) {
		if (v <= d[i]) return (i - 1 + (v - d[i - 1]) / (d[i] - d[i - 1])) / (d.length - 1);
	}
	return 1;
}

/// „94,8" · „742" — nad stovkou desetiny nic neříkají.
export const fmtMbit = (v) => cislo(v, v < 100 ? 1 : 0);

/// Cesta křivky v rámečku `w` × `h`. Šířka odpovídá `delka` vzorkům,
/// ať křivka při měření přirůstá zleva; delší průběh se vejde celý.
export function krivka(body, w, h, delka) {
	if (body.length < 2) return '';
	const max = Math.max(...body, 1);
	const krok = w / (Math.max(delka, body.length) - 1);
	return body
		.map((v, i) => `${i ? 'L' : 'M'}${(i * krok).toFixed(1)} ${(h - 1 - (v / max) * (h - 2)).toFixed(1)}`)
		.join('');
}
