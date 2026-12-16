// Brána: záznam o počítači nesmí tvrdit nic, co z dat neplyne.
//
//   node crates/ui/tests/reportcheck.mjs
//
// Každý případ níž je chyba, která se v záznamu opravdu objevila:
//   · „Aktualizace: služba ručně“ na stroji, kde se instaluje samo
//     (wuauserv má od Windows 10 Start = 3 i při plné automatice),
//   · „TPM: nenalezen“ tam, kde čip je a jen WMI mlčí,
//     a stejně tak mlčení místo „BitLocker: nezjištěno“,
//   · 118 řádků pro jeden Discord, protože ConsentStore klíčuje
//     oprávnění cestou a každá verze si založila vlastní záznam,
//   · chybějící závěr o konci podpory, přestože sestavení v záznamu je.

import { gatherAll, reportText } from '../src/lib/pcreport.js';

const now = Math.floor(Date.parse('2026-08-27T00:00:00Z') / 1000);
// Termíny konce podpory se počítají k dnešku; bez toho by kontrola
// začala padat sama od sebe.
Date.now = () => now * 1000;

// Přenosy, země a vývojářské nástroje: celý sběr nad vymyšlenou službou,
// v datech je schválně všechno, co ven nesmí.
const SLUZBA = {
	report_ident: { verze: '0.1.0+1', jmena: ['NOVAK-PC', 'jnovak', 'Jan Novak'] },
	query_users: { current_user: 'jnovak', users: [{ name: 'jnovak', full_name: 'Jan Novak', admin: true }] },
	query_net_apps: [
		{ identity_key: 'app:a', app_name: 'Prohlizec', rx: 5e9, tx: 2e6, last_ts: now },
		{ identity_key: 'app:b', app_name: 'Hra', rx: 10, tx: 10, last_ts: now }
	],
	query_net_history: { od: now - 86400, body: [[now - 3600, 3e9, 1e6], [now - 3590, 2e9, 1e6]] },
	query_net_mista: [
		['app:a', { adresa: '142.251.36.1', jmeno: 'prg03s-in-f1.1e100.net', rx: 4e9, tx: 1 }, now],
		['app:a', { adresa: '89.102.33.44', jmeno: 'ip-89-102-33-44.net.example.cz', rx: 9e8, tx: 1 }, now],
		['app:a', { adresa: '104.16.1.2', jmeno: null, rx: 5e7, tx: 1 }, now],
		['app:b', { adresa: '192.168.1.20', jmeno: 'telefon-jany.local', rx: 10, tx: 10 }, now]
	],
	query_network: [
		{
			app_name: 'Prohlizec',
			conns: [
				{ proto: 'tcp', local: '192.168.1.5', local_port: 1, remote: '89.102.33.44', remote_port: 443, remote_name: 'ip-89-102-33-44.net.example.cz', state: 'established' },
				{ proto: 'tcp', local: '192.168.1.5', local_port: 2, remote: '192.168.1.20', remote_port: 80, remote_name: 'telefon-jany.local', state: 'established' }
			]
		}
	],
	query_top_history: { aplikace: [['app:a', 'Prohlizec']], body: [[now - 10, 0, 50], [now, 0, 70]] },
	query_startup: [
		{ source: 'run_user', name: 'Sync', command: 'C:\\x\\sync.exe --token abc123XYZ --password=tajne1 https://jan:tajne2@example.cz/?api_key=tajne3 jan.novak@example.cz', enabled: true, system: false },
		{ source: 'run_user', name: 'Roblox for jnovak', command: 'C:\\Users\\Jan Novak\\Desktop\\Klient Acme\\web\\run.exe on NOVAK-PC', enabled: true, system: false }
	],
	query_apps: [
		{ display_name: 'Nastroj', publisher: 'Firma s.r.o. <jan.novak@example.cz>' },
		{ display_name: 'Prehravac pro uzivatele Jan Novak', publisher: '' }
	],
	query_audit: [
		{ ts: now, action: 'purge_ghost', target: 'app:hra', class: 'T1', verdict: 'deny', deny_reason: 'odinstalátor na disku je (D:\\steam\\steam.exe) — použij Odinstalovat' },
		{ ts: now, action: 'delete', target: 'D:\\Fotky\\Jana u more\\img1.jpg', class: 'T1', verdict: 'deny', deny_reason: 'nejde smazat D:\\Fotky\\Jana u more\\img1.jpg' }
	],
	check_devtool_updates: {
		tools: [
			{
				name: 'Git',
				installs: [
					{ version: '2.50.0', path: 'C:\\Program Files\\Git\\cmd\\git.exe', active: true, source: 'installer', update: { latest: '2.56.1', outdated: true } },
					{ version: '2.40.0', path: 'D:\\prace\\Acme\\git.exe', active: false, source: 'standalone', update: null }
				]
			},
			{ name: 'Java', installs: [{ version: '17', path: 'C:\\Program Files\\jdk-17.0.8.7-hotspot', active: false, source: null, update: { latest: '17', outdated: false } }] }
		]
	},
	query_dev_libraries: { managers: [{ kind: 'npm', name: 'npm', packages: [{ name: 'typescript', version: '5' }, { name: '@acme/tajny', version: '1', note: 'file:../tajny' }] }] },
	query_dev_system_libs: { categories: [{ name: '.NET', items: [{ name: 'Runtime', entries: [] }] }] },
	query_devtool_history: [{ ts: now, druh: 'command', nazev: 'projekt acme-web', misto: 'D:\\prace\\Acme', prikazy: ['x'], vysledek: 'ok', kod: 0 }],
	query_dev_projects: { projects: [{ name: 'acme-web', path: 'D:\\prace\\Acme', stacks: ['node'], git: { branch: 'tajna-vetev', dirty: true, ahead: 2 } }] }
};
const volano = [];
async function sber(devtools) {
	const d = await gatherAll(
		async (c, a) => {
			volano.push(c);
			if (c === 'geo_zeme') return a.adresy.map((x) => (x.startsWith('89.') ? 'CZ' : 'US'));
			if (!(c in SLUZBA)) throw 'služba neběží';
			return SLUZBA[c];
		},
		() => {},
		{ devtools, letiste: { PRG: [14.3, 50.1, 'Prague', 'CZ'] } }
	);
	return reportText(d);
}
const bezVyvoje = await sber(false);
const bezVyvojeVolano = [...volano];
const plny = await sber(true);

function opravneni() {
	const out = [];
	// Jedna aplikace, 118 záznamů v registru — reálně naměřeno.
	for (let i = 0; i < 118; i++) {
		out.push({
			capability: 'microphone',
			app: `C:\\Users\\IVA\\AppData\\Local\\Discord\\app-1.0.${9000 + i}\\Discord.exe`,
			app_name: 'Discord',
			group_key: 'c:\\users\\iva\\appdata\\local\\discord\\*\\discord.exe',
			allow: true,
			enforced: false,
			in_use: i === 117,
			last_used: now - i * 3600
		});
	}
	out.push({
		capability: 'webcam',
		app: 'C:\\Program Files\\obs-studio\\bin\\64bit\\obs64.exe',
		app_name: 'obs64',
		group_key: 'c:\\program files\\obs-studio\\bin\\64bit\\obs64.exe',
		allow: false,
		enforced: false,
		in_use: false,
		last_used: null
	});
	return out;
}

function zaznam(zmeny = {}) {
	const perms = opravneni();
	const os = {
		product: 'Windows 10 Pro',
		display_version: '22H2',
		build: 19045,
		ubr: 7663,
		arch: 'x64',
		install_ts: 1603185792,
		update_last_search: now - 3600,
		update_last_install: null,
		update_service_start: 3,
		update_disabled_by_policy: false,
		...(zmeny.os ?? {})
	};
	return reportText({
		now,
		from: now - 86400,
		users: { current_user: 'IVA', users: [{ name: 'IVA' }] },
		security: {
			protection: {
				av: [],
				defender: null,
				fw_domain: true,
				fw_private: true,
				fw_public: true,
				uac_enabled: true,
				uac_admin_prompt: 2,
				secure_boot: null,
				tpm: zmeny.tpm === undefined ? [false, ''] : zmeny.tpm,
				encryption: zmeny.encryption ?? [],
				os
			},
			permissions: perms
		},
		permTotals: perms.map((p) => [p.app, p.capability, 600])
	});
}

const zakladni = zaznam();

/// Záznam s hardwarovou sekcí — kvůli tepelné kaskádě.
function zaznamHw(thermal, system) {
	return reportText({
		now,
		from: now - 86400,
		users: { current_user: 'IVA', users: [{ name: 'IVA' }] },
		system,
		hw: {
			cpu_thermal: { clock_mhz: 3800, max_mhz: 4200, throttling: false, ...thermal },
			disks: [],
			volumes: [],
			devices: []
		}
	});
}

const KONTROLY = [
	[
		'sdílení: nic z tajných údajů v souboru není',
		() => {
			const telo = plny.slice(plny.indexOf('Maskování je automatické'));
			const unik = [
				/novak/i, /89[.-]102[.-]33/, /192\.168\.1/, /telefon|jany/i, /abc123|tajne/, /jan:/,
				/jan\.n|uzivatele jan/i, /acme/i, /fotky|more/i, /vetev/, /img1/
			].filter((r) => r.test(telo));
			if (unik.length) console.log('          uniklo: ' + unik.join(' '));
			return unik.length === 0;
		}
	],
	['přenosy: objem aplikace i součet', () => /Prohlizec\s+5\.00 GB\s+2\.0 MB/.test(plny) && /Celkem: ↓ 5\.00 GB/.test(plny)],
	['přenosy: hodinový průběh', () => /10\.00 GB\s+4\.0 MB {2}Prohlizec 5\.00 GB, Hra 5\.00 GB/.test(plny)],
	[
		'země: město ze jména, země z tabulky, síť po celém světě, doma',
		() =>
			/Česko — Praha\s+4\.00 GB/.test(plny) &&
			/Česko\s+900\.0 MB/.test(plny) &&
			/Cloudflare \(servery/.test(plny) &&
			/Místní síť/.test(plny)
	],
	['zásahy: program zůstane, mazaný soubor ne', () => /je \(D:\\steam\\steam\.exe\) — použij/.test(plny) && /delete .*D:\\…\\\*\.jpg/.test(plny)],
	['spojení: ze serveru jen doména', () => /established\s+example\.cz/.test(plny)],
	['nejnáročnější: podíl, průměr a špička', () => /Prohlizec\s+100 %\s+60\.0 %\s+70\.0 %/.test(plny)],
	[
		'vývoj: verze, stav a cesta',
		() =>
			/\* Git\s+2\.50\.0\s+ZASTARALÉ, je 2\.56\.1/.test(plny) &&
			/Git\s+2\.40\.0\s+neověřeno/.test(plny) &&
			plny.includes('D:\\…\\*.exe') &&
			plny.includes('jdk-17.0.8.7-hotspot')
	],
	['vývoj: balíčky a počty projektů', () => /typescript 5, \(vlastní balíček\) 1/.test(plny) && /v gitu: 1, z toho s neuloženými změnami 1/.test(plny)],
	[
		'vývoj: vypnutá sekce se nezjišťuje ani nevypisuje',
		() => !/VÝVOJÁŘSKÉ NÁSTROJE/.test(bezVyvoje) && !bezVyvojeVolano.some((c) => /dev/.test(c))
	],
	// Verze téže aplikace patří na jeden řádek.
	['oprávnění: verze sloučené do jednoho řádku', () => /Discord {2}\(118 verzí\)/.test(zakladni)],
	[
		'oprávnění: počet záznamů v registru je přiznaný',
		() => /118 záznamů v registru/.test(zakladni)
	],
	[
		'oprávnění: sekce se vešla pod 40 řádků',
		() => {
			const r = zakladni.split('\n');
			const z = r.findIndex((l) => l.includes('Oprávnění aplikací'));
			const k = r.slice(z).findIndex((l) => l.includes('nevynucují'));
			return k > 0 && k < 40;
		}
	],
	// Typ spuštění wuauserv není režim aktualizací.
	[
		'aktualizace: Start = 3 není falešný poplach',
		() => /Aktualizace: zapnuté/.test(zakladni) && !/služba ručně/.test(zakladni)
	],
	[
		'aktualizace: zakázaná služba se pozná',
		() => /Aktualizace: VYPNUTÉ/.test(zaznam({ os: { update_service_start: 4 } }))
	],
	[
		'aktualizace: zákaz zásadou se pozná',
		() => /VYPNUTÉ.*NoAutoUpdate/.test(zaznam({ os: { update_disabled_by_policy: true } }))
	],
	// Nevím se nesmí vydávat za ne.
	['TPM: prázdná specifikace znamená nezjištěno', () => /čip je, stav nezjištěn/.test(zakladni)],
	[
		'TPM: chybějící čip se pozná od nezjištěného',
		() => /nenalezen \(žádný čip/.test(zaznam({ tpm: null }))
	],
	['BitLocker: prázdný seznam neznamená mlčení', () => /BitLocker: {2}nezjištěno/.test(zakladni)],
	[
		'BitLocker: vyplněný svazek se vypíše',
		() => /BitLocker: {2}C: — zapnuté/.test(zaznam({ encryption: [['C:', 1]] }))
	],
	// Závěr, pro který data v záznamu byla už dřív.
	[
		'konec podpory: Windows 10 22H2 se ohlásí',
		() => /po konci podpory \(2025-10-14\)/.test(zakladni)
	],
	[
		'konec podpory: podporovaná verze mlčí',
		() =>
			!/konci podpory/.test(
				zaznam({
					os: { build: 26100, display_version: '24H2', product: 'Windows 11 Enterprise' }
				})
			)
	],
	// Termín závisí na edici, ne jen na sestavení. Enterprise 23H2 je
	// dnes podporované, Home/Pro téhož sestavení už ne.
	[
		'konec podpory: Enterprise má vlastní termín',
		() => {
			const t = zaznam({
				os: { build: 22631, display_version: '23H2', product: 'Windows 11 Enterprise' }
			});
			return /má konec podpory 2026-11-10/.test(t) && !/je po konci podpory/.test(t);
		}
	],
	[
		'konec podpory: Home/Pro téhož sestavení je po termínu',
		() =>
			/je po konci podpory \(2025-11-11\)/.test(
				zaznam({ os: { build: 22631, display_version: '23H2', product: 'Windows 11 Pro' } })
			)
	],
	// LTSC a IoT mají termíny podle konkrétního vydání — hádat je by
	// znamenalo falešný poplach na strojích podporovaných do roku 2032.
	[
		'konec podpory: LTSC mlčí',
		() =>
			!/konci podpory/.test(
				zaznam({
					os: { build: 19044, display_version: '21H2', product: 'Windows 10 IoT Enterprise LTSC' }
				})
			)
	],
	[
		'konec podpory: u Windows 10 se přizná výjimka ESU',
		() => /ESU/.test(zakladni)
	],
	// Windows teplotu jádra nevydávají a Winsent do jádra nesahá.
	// Řádek „teplota — °C (zdroj nedostupné)" nebyl údaj, jen šum.
	[
		'teplota: nedostupná se nevypisuje jako pomlčka',
		() => {
			const t = zaznamHw({ celsius: null, temp_source: 'nedostupné' });
			return !/teplota — °C/.test(t) && /Windows samy nevydávají/.test(t);
		}
	],
	[
		'teplota: naměřená se vypíše i se zdrojem',
		() =>
			/teplota 54 °C \(zdroj PawnIO\)/.test(
				zaznamHw({ celsius: 53.6, temp_source: 'PawnIO' })
			)
	],
	// „Takt pod maximem" bez zátěže je úsporné řízení, ne brzdění.
	// Záznam dřív psal „omezení: ANO" a čtenář radil čistit chlazení.
	[
		'CPU: takt pod maximem v klidu není brzdění',
		() => {
			const t = zaznamHw({ throttling: true }, { cpu_pct: 3, thermal_throttle: false });
			return /brzdění: ne \(takt teď pod maximem při zátěži CPU 3 %\)/.test(t) && !/ANO/.test(t);
		}
	],
	[
		'CPU: skutečné brzdění pod zátěží se ohlásí',
		() =>
			/brzdění: ANO/.test(zaznamHw({ throttling: true }, { cpu_pct: 90, thermal_throttle: true }))
	],
	[
		'CPU: bez údaje o zátěži se ANO netvrdí',
		() => /brzdění: nezjištěno/.test(zaznamHw({ throttling: true }))
	],
	// Okno dat: vysvětlení jen tehdy, když opravdu chybí kus 24 hodin.
	// Dřív se „omezeno startem systému" psalo právě u plného okna.
	[
		'okno dat: plných 24 h bez vysvětlování',
		() => {
			const t = zaznamOkno(now - 86400 + 30, 3 * 86400);
			const r = t.split('\n').find((l) => l.startsWith('Skutečně:')) ?? '';
			return r !== '' && !r.includes('—');
		}
	],
	[
		'okno dat: data od startu systému se tak popíšou',
		() => /— začíná startem systému/.test(zaznamOkno(now - 7200 + 40, 7200))
	],
	// Data začínají dávno po bootu (rychlé spuštění, uspání, počítač
	// vypnutý přes noc) — výpadek služby se tvrdit nesmí, když služba
	// běží déle, než data sahají.
	[
		'okno dat: díra před daty bez startu služby není výpadek',
		() => {
			const t = zaznamOkno(now - 18 * 3600, 3 * 86400, 3 * 86400);
			return /— starší data nejsou \(počítač byl vypnutý/.test(t) && !/výpadek/.test(t);
		}
	],
	[
		'okno dat: bez pingu se výpadek služby netvrdí',
		() => !/výpadek/.test(zaznamOkno(now - 3600, 3 * 86400))
	],
	[
		'okno dat: data od startu služby jsou instalace nebo výpadek',
		() => /— začíná startem služby \(čerstvá instalace nebo výpadek/.test(zaznamOkno(now - 3600, 3 * 86400, 3600 + 20))
	],
	// SID z Entra je GUID objektu v tenantu; nepřeložený stojí i ve
	// sloupci jména.
	[
		'správci z Entra: SID maskovaný i ve jménu',
		() => {
			const sid = 'S-1-12-1-1234567890-123456789-987654321-1122334455';
			const t = reportText({
				now,
				from: now - 86400,
				users: {
					current_user: 'IVA',
					users: [{ name: 'IVA' }],
					foreign_admins: [{ name: sid, kind: 'neznámý', sid }]
				}
			});
			return !t.includes('1234567890') && /S-1-12-1-<tenant>/.test(t);
		}
	]
];

function zaznamOkno(nejstarsi, uptime, sluzbaUptime) {
	return reportText({
		now,
		from: now - 86400,
		users: { current_user: 'IVA', users: [{ name: 'IVA' }] },
		system: { uptime_s: uptime, cpu_pct: 1 },
		ping: sluzbaUptime != null ? { protocol_version: 49, uptime_s: sluzbaUptime } : undefined,
		sysHist: [{ ts: nejstarsi }, { ts: now - 1 }]
	});
}

let chyb = 0;
for (const [popis, test] of KONTROLY) {
	let ok = false;
	try {
		ok = test();
	} catch (e) {
		ok = false;
		console.log('          výjimka: ' + e.message);
	}
	if (!ok) chyb++;
	console.log(`  ${ok ? 'ok  ' : 'CHYBA'}  ${popis}`);
}

console.log(chyb === 0 ? '\nBRÁNA reportcheck: PASS' : `\nBRÁNA reportcheck: FAIL (${chyb})`);
process.exit(chyb === 0 ? 0 : 1);
