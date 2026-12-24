// Zdraví disku ze služby: názvy atributů SMART, jejich význam a tvar
// čísel. Stav a důvody počítá služba (win-sys/smart.rs), tady se jen
// pojmenovávají — verdikt je tak na všech místech stejný.
import { TEPLOTY } from './barvy.js';

/// Stav ze služby → schod, slovo.
export const STAVY = [
	{ trida: null, text: 'neznámý' },
	{ trida: 'ok', text: 'v pořádku' },
	{ trida: 'warn', text: 'pozor' },
	{ trida: 'bad', text: 'špatný' }
];
export const stavDisku = (d) => STAVY[d?.stav] ?? STAVY[0];

/// Plotnový disk snese míň než SSD ($lib/barvy.js TEPLOTY).
export const druhTeploty = (d) => (d?.ssd === false ? 'hdd' : 'disk');
/// Nejvyšší dovolená teplota: od výrobce, jinak obecná mez.
export const mezTeploty = (d) => d?.temp_mez ?? TEPLOTY[druhTeploty(d)][1];

/// „NVMe SSD", „SATA HDD", „USB disk".
export function typDisku(d) {
	const druh = d.ssd === true ? 'SSD' : d.ssd === false ? 'HDD' : 'disk';
	return [d.sbernice, druh].filter(Boolean).join(' ');
}

/// Objem disku desítkově, jako na krabici: „93.4 TB", „500 GB".
export function fmtDisk(b) {
	if (b == null) return '—';
	if (b >= 1e12) return `${(b / 1e12).toFixed(b >= 1e13 ? 1 : 2)} TB`;
	if (b >= 1e9) return `${(b / 1e9).toFixed(b >= 1e10 ? 0 : 1)} GB`;
	return `${(b / 1e6).toFixed(0)} MB`;
}

export const cislo = (n) => (n == null ? '—' : n.toLocaleString('cs-CZ'));

/// Hodiny běhu lidsky: „2 r 131 d", „12 d", „5 h".
export function dobaBehu(h) {
	if (h == null) return '';
	const dni = Math.floor(h / 24);
	if (dni >= 365) return `${Math.floor(dni / 365)} r ${dni % 365} d`;
	return dni ? `${dni} d` : `${h} h`;
}

// id: [název, co to znamená]
const ATRIBUTY = {
	1: ['Chyby čtení', 'Opravené chyby při čtení. Seagate sem píše složené číslo, vysoká hodnota sama chybu neznamená.'],
	2: ['Propustnost', 'Celkový výkon disku.'],
	3: ['Čas roztočení', 'Jak dlouho se plotny roztáčejí.'],
	4: ['Roztočení a zastavení', 'Kolikrát se plotny roztočily.'],
	5: ['Vyměněné sektory', 'Vadná místa, která disk nahradil rezervou. Zdravý disk má nulu; když číslo roste, zálohuj.'],
	7: ['Chyby vystavení', 'Nepřesné najetí hlavy. Seagate sem píše složené číslo, vysoká hodnota sama chybu neznamená.'],
	8: ['Rychlost vystavení', 'Jak rychle hlavy najíždějí na místo.'],
	9: ['Hodiny provozu', 'Jak dlouho byl disk zapnutý.'],
	10: ['Opakované roztočení', 'Kolikrát se plotny nepodařilo roztočit napoprvé. Má být nula.'],
	11: ['Opakovaná kalibrace', 'Kolikrát se hlavy musely znovu srovnat.'],
	12: ['Počet zapnutí', 'Kolikrát byl disk zapnutý.'],
	169: ['Zbývající životnost', 'Odhad výrobce.'],
	170: ['Rezervní bloky', 'Kolik náhradních bloků ještě zbývá.'],
	171: ['Chyby zápisu buněk', 'Kolikrát se nepodařilo zapsat do paměti.'],
	172: ['Chyby mazání buněk', 'Kolikrát se nepodařilo smazat blok paměti.'],
	173: ['Opotřebení buněk', 'Kolikrát se bloky v průměru přepsaly.'],
	174: ['Nečekaná vypnutí', 'Kolikrát disk přišel o proud bez vypnutí.'],
	175: ['Ochrana při výpadku', 'Stav kondenzátorů, které dokončí zápis bez proudu.'],
	177: ['Opotřebení buněk', 'Vyrovnávání zápisů; hodnota klesá od 100 k nule.'],
	179: ['Použité rezervní bloky', 'Kolik náhradních bloků už disk spotřeboval.'],
	180: ['Volné rezervní bloky', 'Kolik náhradních bloků ještě zbývá.'],
	181: ['Chyby zápisu buněk', 'Kolikrát se nepodařilo zapsat do paměti.'],
	182: ['Chyby mazání buněk', 'Kolikrát se nepodařilo smazat blok paměti.'],
	183: ['Zpomalení linky', 'Kolikrát se spojení SATA přepnulo na nižší rychlost. Bývá to kabel.'],
	184: ['Chyby přenosu uvnitř disku', 'Data se poškodila mezi mezipamětí a plotnou. Má být nula.'],
	187: ['Neopravené chyby', 'Čtení, které se nepodařilo zachránit. Má být nula.'],
	188: ['Vypršené příkazy', 'Disk neodpověděl včas. Bývá to napájení nebo kabel.'],
	189: ['Zápis mimo výšku', 'Hlava při zápisu letěla příliš vysoko.'],
	190: ['Teplota (rezerva)', 'Hodnota je 100 minus teplota; čím nižší, tím je disk teplejší.'],
	191: ['Otřesy', 'Kolikrát otřes přerušil práci disku.'],
	192: ['Nouzové zaparkování', 'Kolikrát se hlavy zaparkovaly při ztrátě proudu.'],
	193: ['Parkování hlav', 'Kolikrát se hlavy zaparkovaly. Roste i v běžném provozu.'],
	194: ['Teplota', 'Teplota disku.'],
	195: ['Opravy ECC', 'Chyby, které disk opravil za běhu.'],
	196: ['Pokusy o výměnu sektoru', 'Kolikrát se disk snažil přesunout data z vadného místa.'],
	197: ['Podezřelé sektory', 'Místa, která teď nejdou přečíst. Zdravý disk má nulu; zálohuj.'],
	198: ['Neopravitelné sektory', 'Místa, která nešla přečíst ani při kontrole. Zdravý disk má nulu.'],
	199: ['Chyby přenosu (CRC)', 'Data se poškodila cestou k disku. Skoro vždy je to kabel, ne disk.'],
	200: ['Chyby zápisu', 'Chyby při zápisu na plotnu.'],
	202: ['Zbývající životnost', 'Odhad výrobce.'],
	206: ['Chyby zápisu buněk', 'Kolikrát se nepodařilo zapsat do paměti.'],
	210: ['Obnovy z RAIN', 'Kolikrát disk data dopočítal z kontrolních součtů.'],
	218: ['Chyby přenosu (CRC)', 'Data se poškodila cestou k disku. Bývá to kabel.'],
	225: ['Parkování hlav', 'Kolikrát se hlavy zaparkovaly.'],
	230: ['Opotřebení', 'Odhad výrobce.'],
	231: ['Zbývající životnost', 'Odhad výrobce.'],
	232: ['Rezervní prostor', 'Kolik náhradních bloků ještě zbývá.'],
	233: ['Opotřebení paměti', 'Hodnota klesá od 100 k nule.'],
	235: ['Nečekaná vypnutí', 'Kolikrát disk přišel o proud bez vypnutí.'],
	240: ['Hodiny hlav', 'Jak dlouho byly hlavy nad plotnou.'],
	241: ['Celkem zapsáno', 'Za celou dobu; jednotku si volí výrobce.'],
	242: ['Celkem přečteno', 'Za celou dobu; jednotku si volí výrobce.'],
	246: ['Celkem zapsáno', 'V sektorech.'],
	254: ['Ochrana při pádu', 'Kolikrát disk zaparkoval hlavy při pádu.']
};

const hex = (n, m) => n.toString(16).toUpperCase().padStart(m, '0');
/// Kde syrové číslo jde přečíst, ukáže se čitelně; hex je v tooltipu.
function citelne(a, d) {
	if (a.id === 9 && d.power_on_hours != null) return `${cislo(d.power_on_hours)} h`;
	if ((a.id === 190 || a.id === 194) && d.temp_c != null) return `${d.temp_c} °C`;
	// Horní bajty tu mají výrobci pro sebe, hodiny jsou ve spodních čtyřech.
	if (a.id === 240 && d.ssd === false) return `${cislo(a.raw % 2 ** 32)} h`;
	return cislo(a.raw);
}

/// Schod řádku — táž pravidla, podle kterých služba skládá důvody.
function stavAtributu(a, d) {
	const pod = (v) => a.prah > 0 && v <= a.prah;
	const teplota = a.id === 190 || a.id === 194;
	if (pod(a.hodnota)) return a.predpoved && !teplota ? 'bad' : 'warn';
	if (d.ssd !== true && [5, 197, 198].includes(a.id) && a.raw % 2 ** 32 > 0) return 'warn';
	return 'ok';
}

/// Tabulka SMART u SATA a USB disků.
export function radkyAta(d) {
	return d.atributy.map((a) => {
		const [nazev, popis] = ATRIBUTY[a.id] ?? ['Údaj výrobce', 'Význam zná jen výrobce disku.'];
		return {
			id: hex(a.id, 2),
			nazev,
			popis,
			hodnota: a.hodnota,
			nejhorsi: a.nejhorsi,
			prah: a.prah,
			raw: citelne(a, d),
			hex: hex(a.raw, 12),
			stav: stavAtributu(a, d)
		};
	});
}

/// Totéž u NVMe: disk vydává přímo pojmenované hodnoty.
export function radkyNvme(d) {
	const r = (nazev, popis, hodnota, stav = 'ok') => ({ nazev, popis, hodnota, stav });
	const nic = (v, f = cislo) => (v == null ? '—' : f(v));
	return [
		r('Kritická varování', 'Příznaky, kterými disk sám hlásí problém. Mají být prázdné.', d.critical ? `0x${hex(d.critical, 2)}` : nic(d.critical, () => 'žádná'), d.critical ? 'bad' : 'ok'),
		r('Náhradní bloky', 'Kolik rezervy na vadná místa zbývá.', nic(d.spare_pct, (v) => `${v} %`), d.spare_pct != null && d.spare_pct < d.spare_mez ? 'bad' : 'ok'),
		r('Mez náhradních bloků', 'Pod tímhle číslem disk začne varovat.', nic(d.spare_mez, (v) => `${v} %`)),
		r('Spotřebovaná životnost', 'Odhad výrobce podle zapsaných dat. I přes 100 % může disk dál fungovat.', nic(d.used_pct, (v) => `${v} %`), d.used_pct >= 100 ? 'bad' : d.used_pct >= 80 ? 'warn' : 'ok'),
		r('Chyby dat', 'Kolikrát disk nedokázal data opravit. Má být nula.', nic(d.chyby_dat), d.chyby_dat ? 'warn' : 'ok'),
		r('Záznamy v deníku chyb', 'Bývají i u zdravého disku, třeba po neznámém příkazu.', nic(d.zaznamu_chyb)),
		r('Nečekaná vypnutí', 'Kolikrát disk přišel o proud bez vypnutí.', nic(d.nahla_vypnuti)),
		r('Hodiny provozu', 'Jak dlouho byl disk zapnutý.', nic(d.power_on_hours)),
		r('Počet zapnutí', 'Kolikrát byl disk zapnutý.', nic(d.zapnuti)),
		r('Příkazy ke čtení', 'Za celou dobu.', nic(d.prikazu_cteni)),
		r('Příkazy k zápisu', 'Za celou dobu.', nic(d.prikazu_zapisu)),
		r('Čas v práci', 'Jak dlouho disk vyřizoval příkazy.', nic(d.zaneprazdnen_min, (v) => `${cislo(Math.round(v / 60))} h`)),
		r('Čas nad mezní teplotou', 'Jak dlouho byl disk horký.', nic(d.horko_min, (v) => `${cislo(v)} min`)),
		...(d.cidla.length > 1 ? [r('Jednotlivá čidla', 'Teploty na různých místech disku.', d.cidla.map((c) => `${c} °C`).join(' · '))] : [])
	];
}
