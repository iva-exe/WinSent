// Mapa v Network: projekce, odhad polohy serveru a tvar spojnic.
// Data jsou v lib/mapa-data.json (dělá je tools/mapa/svet.mjs).

/// Šířka světa v jednotkách mapy; obrysy zemí jsou v nich předpočítané.
export const SIRKA = 1000;
// Výřez od severu Grónska po Ohňovou zemi; Antarktida jen zabírá místo.
const SEVER = 83.5;
const JIH = -56;

// Natural Earth I (B. Šavrič, T. Patterson) — polynom z d3-geo.
function surove(lon, lat) {
	const l = (lon * Math.PI) / 180;
	const p = (lat * Math.PI) / 180;
	const p2 = p * p;
	const p4 = p2 * p2;
	return [
		l * (0.8707 - 0.131979 * p2 + p4 * (-0.013791 + p4 * (0.003971 * p2 - 0.001529 * p4))),
		p * (1.007226 + p2 * (0.015085 + p4 * (-0.044475 + 0.028874 * p2 - 0.005916 * p4)))
	];
}
const K = SIRKA / (2 * surove(180, 0)[0]);
const Y0 = surove(0, SEVER)[1];

/// Zeměpisná poloha → jednotky mapy.
export function promitni(lon, lat) {
	const [x, y] = surove(lon, lat);
	return [SIRKA / 2 + x * K, (Y0 - y) * K];
}
export const VYSKA = promitni(0, JIH)[1];

// ── poloha ──

// Kódy měst, které letiště stejného jména nemají.
const MESTA = { PAR: 'CDG', LON: 'LHR', MIL: 'MXP', NYC: 'JFK', STO: 'ARN', CHI: 'ORD', TYO: 'NRT', ROM: 'FCO', BUH: 'OTP', MOW: 'SVO', WAS: 'IAD', SAO: 'GRU', SEL: 'ICN', OSA: 'KIX' };

const AWS = {
	'us-east-1': 'IAD', 'us-east-2': 'CMH', 'us-west-1': 'SFO', 'us-west-2': 'PDX',
	'ca-central-1': 'YUL', 'sa-east-1': 'GRU',
	'eu-central-1': 'FRA', 'eu-central-2': 'ZRH', 'eu-west-1': 'DUB', 'eu-west-2': 'LHR',
	'eu-west-3': 'CDG', 'eu-north-1': 'ARN', 'eu-south-1': 'MXP',
	'ap-northeast-1': 'NRT', 'ap-northeast-2': 'ICN', 'ap-northeast-3': 'KIX',
	'ap-southeast-1': 'SIN', 'ap-southeast-2': 'SYD', 'ap-south-1': 'BOM', 'ap-east-1': 'HKG',
	'me-south-1': 'BAH', 'me-central-1': 'DXB', 'af-south-1': 'CPT', 'il-central-1': 'TLV'
};

// Velké sítě pojmenovávají servery podle letiště u datového centra.
// Platí jen u domén, kde je ten zvyk známý — „prg" kdekoli jinde nic
// neznamená.
const VZORY = [
	/^([a-z]{3})\d{2}[a-z]\d*.*\.1e100\.net$/,
	/\.([a-z]{3})\d+(?:-[a-z]\d+)?\.r\.cloudfront\.net$/,
	/-([a-z]{3})\d+\.(?:facebook|fbcdn|instagram|whatsapp)\.(?:com|net)$/,
	/-([a-z]{3})\d{3}-[a-z0-9-]+\.\d+\.oca\.nflxvideo\.net$/
];

/// Kód letiště z jména serveru, nebo null.
export function letisteZeJmena(jmeno) {
	const j = (jmeno ?? '').toLowerCase().replace(/\.$/, '');
	if (!j) return null;
	for (const v of VZORY) {
		const m = v.exec(j);
		if (m) {
			const k = m[1].toUpperCase();
			return MESTA[k] ?? k;
		}
	}
	if (j.endsWith('.compute-1.amazonaws.com')) return 'IAD';
	const aws = /\.([a-z]{2}-[a-z]+-\d)\.compute\.amazonaws\.com$/.exec(j);
	return aws ? (AWS[aws[1]] ?? null) : null;
}

// Sítě, kde jedna adresa odpovídá z desítek měst naráz (anycast) a
// provoz vždycky vyřídí ta nejbližší pobočka. Zem z tabulky je u nich
// sídlo firmy — čára by vedla do Ameriky, i když data jdou odvedle.
const ANYCAST = [
	['Cloudflare', [
		'1.1.1.0/24', '1.0.0.0/24', '173.245.48.0/20', '103.21.244.0/22', '103.22.200.0/22',
		'103.31.4.0/22', '141.101.64.0/18', '108.162.192.0/18', '190.93.240.0/20',
		'188.114.96.0/20', '197.234.240.0/22', '198.41.128.0/17', '162.158.0.0/15',
		'162.159.0.0/16', '104.16.0.0/13', '104.24.0.0/14', '172.64.0.0/13', '131.0.72.0/22'
	], ['2400:cb00:', '2606:4700:', '2803:f800:', '2405:b500:', '2405:8100:', '2a06:98c', '2c0f:f248:']],
	['Fastly', ['151.101.0.0/16', '199.232.0.0/16', '146.75.0.0/16'], ['2a04:4e42:']],
	['Google DNS', ['8.8.8.0/24', '8.8.4.0/24'], ['2001:4860:4860:']],
	['Quad9', ['9.9.9.0/24', '149.112.112.0/24'], ['2620:fe:']]
];
const cislo4 = (ip) => ip.split('.').reduce((a, b) => a * 256 + +b, 0);
const ANYCAST4 = ANYCAST.flatMap(([jmeno, v4]) =>
	v4.map((r) => {
		const [ip, n] = r.split('/');
		const od = cislo4(ip);
		return [od, od + 2 ** (32 - n), jmeno];
	})
);

/// Provozovatel anycast sítě, do které adresa patří, nebo null.
export function anycast(ip) {
	if (ip.includes(':')) {
		const a = ip.toLowerCase();
		return ANYCAST.find(([, , v6]) => v6.some((p) => a.startsWith(p)))?.[0] ?? null;
	}
	const n = cislo4(ip);
	return ANYCAST4.find(([od, po]) => n >= od && n < po)?.[2] ?? null;
}

/// Adresa, která má na mapě světa co dělat (ne místní síť).
export function naInternetu(ip) {
	if (!ip) return false;
	if (ip.includes(':')) return /^[23]/.test(ip);
	const [a, b] = ip.split('.').map(Number);
	return !(
		a === 0 || a === 10 || a === 127 || a >= 224 ||
		(a === 100 && b >= 64 && b < 128) ||
		(a === 169 && b === 254) ||
		(a === 172 && b >= 16 && b < 32) ||
		(a === 192 && b === 168)
	);
}

const jmenaZemi = new Intl.DisplayNames(['cs'], { type: 'region' });
/// Kód země → české jméno.
export function jmenoZeme(cc) {
	try {
		return jmenaZemi.of(cc);
	} catch {
		return cc;
	}
}

const CESKY = {
	Prague: 'Praha', Vienna: 'Vídeň', Warsaw: 'Varšava', Munich: 'Mnichov', Paris: 'Paříž',
	London: 'Londýn', Milan: 'Milán', Rome: 'Řím', Zurich: 'Curych', Copenhagen: 'Kodaň',
	Brussels: 'Brusel', Budapest: 'Budapešť', Bucharest: 'Bukurešť', Lisbon: 'Lisabon',
	Athens: 'Atény', Moscow: 'Moskva', Singapore: 'Singapur', Tokyo: 'Tokio',
	'Frankfurt am Main': 'Frankfurt', Geneva: 'Ženeva', Krakow: 'Krakov', Kraków: 'Krakov'
};
export const jmenoMesta = (m) => CESKY[m] ?? m;

// Starší jména pásem, která prohlížeč pořád vrací.
const ZONY = { Calcutta: 'Kolkata', Saigon: 'Ho_Chi_Minh', Katmandu: 'Kathmandu', Rangoon: 'Yangon', Kiev: 'Kyiv', Faeroe: 'Faroe', Asmera: 'Asmara', Godthab: 'Nuuk' };

/// Poloha počítače podle časového pásma Windows: [lon, lat].
///
/// Veřejnou adresu počítač za routerem sám nezná a ptát se na ni cizí
/// služby by znamenalo prozradit se jí. Přesnost vychází stejně —
/// z adresy by se poznala taky jen zem.
export function polohaPocitace(zony, pasmo = Intl.DateTimeFormat().resolvedOptions().timeZone) {
	const j = (pasmo ?? '').split('/').at(-1);
	return zony[j] ?? zony[ZONY[j]] ?? [(-new Date().getTimezoneOffset() / 60) * 15, 45];
}

// ── spojnice ──

/// Řídicí bod oblouku mezi dvěma body na obrazovce: vyklenutý nahoru,
/// tím víc, čím je dál.
export function vrchol(a, b) {
	const dx = b[0] - a[0];
	const dy = b[1] - a[1];
	const d = Math.hypot(dx, dy) || 1;
	// Kolmice, ze dvou možných ta, která míří nahoru.
	let nx = -dy / d;
	let ny = dx / d;
	if (ny > 0) {
		nx = -nx;
		ny = -ny;
	}
	const v = Math.min(d * 0.42, 190);
	return [(a[0] + b[0]) / 2 + nx * v, (a[1] + b[1]) / 2 + ny * v];
}

/// Bod na oblouku, t 0…1.
export function naOblouku(a, c, b, t) {
	const u = 1 - t;
	return [
		u * u * a[0] + 2 * u * t * c[0] + t * t * b[0],
		u * u * a[1] + 2 * u * t * c[1] + t * t * b[1]
	];
}

/// Kolik teček jede po čáře při dané rychlosti (B/s): 0 bez provozu,
/// jinak 1–7 po řádech, ať je vidět i pár kB vedle stahování hry.
export function tecek(bps) {
	if (bps < 1) return 0;
	return Math.max(1, Math.min(7, Math.round(Math.log10(bps)) - 1));
}
