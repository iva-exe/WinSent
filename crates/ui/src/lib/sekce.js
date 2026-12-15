// Sekce na časové ose: která aplikace v tu chvíli systém nejvíc
// zatěžovala. Čistý výpočet bez DOM, testuje ho tests/sekcecheck.mjs.

const KROKY = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 14400];

/// Nejbližší „hezký" krok, který není menší než `s` sekund.
export function hezkyKrok(s) {
	return KROKY.find((k) => k >= s) ?? KROKY[KROKY.length - 1];
}

// Bod platí do dalšího bodu, nejvýš ale takhle dlouho — přes díru
// v měření se sekce natáhnout nesmí. Doplněná historie má bod za minutu.
const PLATI_S = 90;

function dolniMez(body, t) {
	let lo = 0;
	let hi = body.length;
	while (lo < hi) {
		const m = (lo + hi) >> 1;
		if (body[m].ts < t) lo = m + 1;
		else hi = m;
	}
	return lo;
}

/// `body` = [{ ts, key, name, sys }] seřazené podle času (prázdný klíč =
/// v tu chvíli nikdo, sekci jen ukončí), okno ⟨a, b⟩,
/// `krok` = nejkratší úsek, který se ještě kreslí zvlášť. Kratší
/// střídání se sloučí pod aplikaci, která v úseku zatěžovala víc.
/// Úseky jsou zarovnané na násobky kroku, takže se sekce při posunu
/// osy nepřelévají.
export function sestavSekce(body, a, b, krok) {
	if (!body.length || !(b > a)) return [];
	const prvni = Math.floor(a / krok) * krok;
	const pocet = Math.ceil((b - prvni) / krok);
	const useky = Array.from({ length: pocet }, () => null);
	for (let i = dolniMez(body, prvni - PLATI_S); i < body.length; i++) {
		const p = body[i];
		if (p.ts >= b) break;
		if (!p.key) continue;
		const od = Math.max(p.ts, prvni);
		const do_ = Math.min(body[i + 1]?.ts ?? Infinity, p.ts + PLATI_S, b);
		for (let t = od; t < do_; ) {
			const k = Math.floor((t - prvni) / krok);
			const konec = Math.min(do_, prvni + (k + 1) * krok);
			const u = (useky[k] ??= new Map());
			const z = u.get(p.key) ?? { name: p.name, vaha: 0, s: 0 };
			// Váha podle zátěže: sekunda na 90 % řekne víc než na 2 %.
			z.vaha += (konec - t) * Math.max(p.sys, 0.1);
			z.s += konec - t;
			u.set(p.key, z);
			t = konec;
		}
	}
	const out = [];
	useky.forEach((u, k) => {
		if (!u) return;
		let [key, z] = [...u.entries()].reduce((x, y) => (y[1].vaha > x[1].vaha ? y : x));
		const od = prvni + k * krok;
		const posl = out[out.length - 1];
		if (posl && posl.key === key && posl.do === od) {
			posl.do = od + krok;
			posl.vaha += z.vaha;
			posl.s += z.s;
		} else {
			out.push({ key, name: z.name, od, do: od + krok, vaha: z.vaha, s: z.s });
		}
	});
	return out.map((s) => ({
		key: s.key,
		name: s.name,
		od: Math.max(s.od, a),
		do: Math.min(s.do, b),
		sys: s.vaha / s.s
	}));
}
