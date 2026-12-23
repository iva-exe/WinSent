//! Skrývání soukromých údajů v tom, co můstek předá ven.
//!
//! Stejná pravidla jako záznam o počítači (src/lib/pcreport.js), jen
//! přísnější tam, kde se text nedá předem prohlédnout: u záznamu ho
//! uživatel vidí, než soubor pošle, tady ne.
//!
//! Prochází přes ni KAŽDÝ text odpovědi (`hodnota`), ne jen ta pole,
//! u kterých se citlivý obsah čeká. Bez seznamu účtů se neodpoví vůbec.

use regex::{Captures, Regex};
use serde_json::Value;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::LazyLock;

/// Nejdelší text v odpovědi; výpis pádu má vlastní strop.
const STROP_TEXTU: usize = 1500;

/// Značka „tohle je verze“ na začátku textu — viz `verze`.
const VERZE: char = '\u{1}';
/// Značka „dlouhý text“ — viz `dlouhy`.
const DLOUHY: char = '\u{2}';

/// Značka „tohle je síťová adresa nebo jméno serveru“ — viz `sit`.
const SIT: char = '\u{3}';
const VLASTNI_IP: &str = "(vlastní adresa)";

/// Číslo verze. Čtyřdílná verze vypadá jako IP adresa a maska by z ní
/// udělala 2.1.x.x; výjimku dostane jen text, který jako verze vypadá celý.
pub fn verze(s: &str) -> String {
    let ok = s.len() <= 48
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || " .+-_()/,".contains(c));
    if ok {
        format!("{VERZE}{s}")
    } else {
        s.to_string()
    }
}

/// Text, který se smí předat delší (výpis pádu).
pub fn dlouhy(s: &str) -> String {
    format!("{DLOUHY}{s}")
}

/// Údaj ze síťových výpisů: cizí adresy jdou ven celé, skrývá se jen
/// vlastní adresa počítače.
pub fn sit(s: &str) -> String {
    format!("{SIT}{s}")
}

fn re(s: &str) -> Regex {
    Regex::new(s).expect("vzor masky")
}

macro_rules! vzor {
    ($jmeno:ident, $s:expr) => {
        static $jmeno: LazyLock<Regex> = LazyLock::new(|| re($s));
    };
}

vzor!(MAC, r"\b(?:[0-9A-Fa-f]{2}[:-]){5}[0-9A-Fa-f]{2}\b");
vzor!(IPV6, r"[0-9A-Fa-f:]*:[0-9A-Fa-f:.]*");
vzor!(IPV4, r"\b(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})\b");
vzor!(
    PRED_VERZI,
    r#"(?i)(?:^|[^\p{L}])(?:verz\p{L}*|version|ver\.)(?:\s+\p{L}+)?["']?\s*[:=]?\s*["']?$|\b(?:jdk|jre)-?$|\.(?:exe|dll)</Data>\s*<Data>$|version\s*\nSig\[\d+\]\.Value=$|0x[0-9a-f]{16}\s+\d+\s+$"#
);
vzor!(SID, r"S-1-5-21-\d+-\d+-\d+-(\d+)");
vzor!(SID_ENTRA, r"S-1-12-1-\d+-\d+-\d+-\d+");
vzor!(MAIL, r"[\w.+-]+@[\w-]+(?:\.[\w-]+)*\.[A-Za-z]{2,}\b");
vzor!(
    URL,
    r#"(?i)\b([a-z][a-z0-9+.-]*)://(?:[^/\s@"']*@)?([^/\s"'<>?#:@]+)(:\d+)?([^\s"'<>]*)"#
);
vzor!(
    PROFIL,
    r#"(?i)((?:[A-Za-z]:|\\{2,4}[^\\/]+|HarddiskVolume\d+|Volume\{[^}]*\}|%SystemDrive%|/(?:mnt/)?[a-z])[\\/]{1,2}Users[\\/]{1,2})([^\\/:*?"<>|\r\n]+)"#
);
vzor!(DOMOV, r#"(?i)([\\/]home[\\/])([^\\/\s:*?"'<>|]+)"#);
// Čím může začínat cesta. Co smí stát před ní, rozhoduje „zacatek_cesty“.
vzor!(
    KOREN,
    r#"(?ix)
    (?P<disk> [a-z]:[\\/]+
      | \\{1,2}Device\\{1,2}HarddiskVolume\d+[\\/]+
      | \\{1,2}[?.]\\{1,2}Volume\{[^}]*\}[\\/]+
      | %SystemDrive%[\\/]+ )
    | (?P<unc> \\{2,4}(?:\?\\{1,2}UNC\\{1,2})? ) (?P<srv> <server> | [^\\/\s?"'<>.][^\\/\s?"'<>]* )
    | (?P<prof> (?: /(?:mnt/)?[a-z]/Users/<uživatel>
        | [\\/]home[\\/]<uživatel>
        | (?:%HOMEDRIVE%)?%(?:USERPROFILE|HOMEPATH)%
        | \$env:USERPROFILE | \$\{?HOME\}? | ~ ) [\\/]+ )
    | (?P<one> %OneDrive\w*%[\\/]+ | \$env:OneDrive\w*[\\/]+ )
    "#
);
vzor!(PROGRAM, r"(?i)\.(?:exe|dll|sys|msi|scr|ocx|drv|cpl|jar|bat|cmd|ps1|vbs|lnk)");
// Skript a zástupce pojmenoval člověk, program ne.
vzor!(BINARKA, r"(?i)\.(?:exe|dll|sys|msi|scr|ocx|drv|cpl|jar)$");
vzor!(
    DOKUMENT,
    r"(?i)\.(?:docx?|docm|xls[xmb]?|pdf|txt|rtf|od[tsp]|pp[ts]x?|csv|jpe?g|png|heic|mp[34]|mov|zip|rar|7z|msg|eml|pst|psd|dwg|accdb|mdb|kdbx)(?:\W|$)"
);
vzor!(PRIPONA, r"\.[A-Za-z0-9]{1,4}\b");
vzor!(SLOVO, r"\S+");
vzor!(LOMITKO_V_SLOVE, r"[\p{L}\p{N}_.]{2,}/[\p{L}\p{N}_.]{2,}");
vzor!(POCITAC, r"(?i)(<Computer>)[^<]*(</Computer>)");

// Celá jména voleb („pass“) a kusy slov („db_password“).
const TAJNE: &str = r"(?:[\w-]*(?:token|passw(?:or)?d|passphrase|pwd|heslo|secret|api[-_]?key|access[-_]?key|auth[-_]?key|license[-_]?key|credential|connectionstring)[\w-]*|(?:[\w-]*[-_])?(?:pass|pw|pin|psk|key))";
static TAJNE_ROVNA: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r#"(?i)((?:^|[^\p{{L}}\p{{N}}]){TAJNE}(?:\\?["']|&quot;)?\s*[=:]\s*)(\\"[^"]*"|"(?:\\.|[^"\\])*"|'[^']*'|&quot;.*?&quot;|[^\s"'&,}}]+)"#
    ))
});
static TAJNE_PREP: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r#"(?i)((?:^|[\s"'])(?:--?|/){TAJNE}\s+)("[^"]*"|'[^']*'|[^\s"'-]\S*)"#
    ))
});
// Přihlašovací jméno, případně i s heslem za dvojtečkou.
vzor!(
    PRIHLASENI,
    r#"(?i)((?:^|\s)(?:--?(?:proxy-)?user(?:name)?(?:\s+|=)|/user(?:name)?:|-u\s+))("[^"]*"|'[^']*'|[^\s"'-]\S*)"#
);
// Krátké „-p heslo“ má u jiných programů jiný význam (svchost -p, -p 8080),
// takže platí jen vedle „-u“ nebo u známých nástrojů.
vzor!(
    S_HESLEM,
    r"(?i)(?:^|\s)-u\b|\b(?:mysql\w*|mariadb\w*|sqlcmd|bcp|osql|psexec\w*|7z\w*|rar|winrar|unrar|sshpass|plink|pscp)(?:\.exe)?\b"
);
vzor!(KRATKE_HESLO, r#"(\s-[pP])(\s+|[=:])?("[^"]*"|'[^']*'|[^\s"'-][^\s"']*)"#);
vzor!(ULOHA_HESLO, r#"(?i)(\s/r[up](?:\s+|:))("[^"]*"|[^\s"]+)"#);
// Volba v příkazu: heslo sahá až k mezeře, i s čárkou nebo „&“.
static TAJNE_VOLBA: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r#"(?i)((?:^|[\s"'])(?:--?|/){TAJNE}[=:])("(?:\\.|[^"\\])*"|'[^']*'|[^\s"']+)"#
    ))
});
vzor!(SOUBOR_URI, r"(?i)\bfile:/{2,}([a-z])(?::|%3A)");
vzor!(SOUBOR_URI_SIT, r"(?i)\bfile://([^/\s])");
vzor!(SKRIPT, r"(?i)\.(?:vbs|vbe|ps1|bat|cmd|pyw?|lnk|ahk|ovpn|rdp|conf|cfg|ini)(?:\W|$)");
vzor!(NET_USE, r"(?i)(\bnet1?(?:\.exe)?\W{1,3}(?:use|user)\s)[^\n]*");
vzor!(NOSIC, r"(?i)\b(bearer|basic)\s+[A-Za-z0-9+/._~=-]{8,}");
vzor!(
    KLICE,
    r"\b(?:gh[pousr]_[A-Za-z0-9]{16,}|github_pat_\w{16,}|glpat-[\w-]{16,}|(?:sk|rk|pk)_(?:live|test)_\w{8,}|sk-[\w-]{16,}|A[KS]IA[0-9A-Z]{12,}|AIza[\w-]{20,}|npm_[A-Za-z0-9]{20,}|hf_[A-Za-z0-9]{20,}|pypi-[\w-]{20,}|xox[abprs]-[\w-]{10,}|eyJ[\w-]{8,}\.[\w-]{8,}\.[\w-]*)"
);
vzor!(DLOUHY_KLIC, r"[A-Za-z0-9+/=_]{40,}");
vzor!(CESTA, r#"([A-Za-z]:[\\/]+)((?:<uživatel>|[^"<>|*?\r\n])+)"#);

vzor!(
    VESTAVENE,
    r"(?i)^(administrator|guest|defaultaccount|wdagutilityaccount|defaultuser\d*)$"
);
// Slova, která by jako jméno rozbila půlku odpovědi.
vzor!(
    OBECNA,
    r"(?i)^(admin|administrators?|user|users|uživatel|uzivatel|host|guest|home|doma|test|pc|počítač|pocitac|desktop|laptop|windows|microsoft|system|local|public|default|game|games|gamer|steam|nvidia|intel|amd|office|workgroup|all users|default user)$"
);

/// Složky pod C:\Users, které nepatří žádnému člověku.
const NEPROFILY: [&str; 5] = ["all users", "default user", "default", "public", "desktop.ini"];
/// Složky profilu, jejichž jméno dávají Windows; každá jiná je uživatelova.
const ZNAME_SLOZKY: [&str; 12] = [
    "desktop", "documents", "downloads", "pictures", "music", "videos", "saved games", "contacts",
    "favorites", "links", "searches", "3d objects",
];

pub fn vestaveny_ucet(jmeno: &str) -> bool {
    VESTAVENE.is_match(jmeno.trim())
}

/// Co se na tomhle počítači nesmí objevit v odpovědi.
#[derive(Default)]
pub struct Maska {
    /// Jména profilů malými písmeny, nejdelší první.
    profily: Vec<String>,
    /// (vzor, náhrada) pro závěrečný průchod.
    jmena: Vec<(Regex, &'static str)>,
    /// Vlastní adresy počítače. None = nezjištěné, a pak se síťové
    /// výpisy zkracují jako každý jiný text.
    vlastni: Option<Vec<IpAddr>>,
    /// Ochranu vypnul uživatel v Nastavení: ven jde všechno, jak je.
    otevrena: bool,
}

impl Maska {
    /// `ucty`: přihlašovací jména a složky profilů. `cela`: celá jména lidí.
    pub fn nova(ucty: &[String], cela: &[String], pocitac: &[String], domeny: &[String]) -> Self {
        let mut profily: Vec<String> = ucty
            .iter()
            .chain(cela)
            .map(|n| n.trim().to_lowercase())
            .filter(|n| !n.is_empty() && !NEPROFILY.contains(&n.as_str()))
            .collect();
        profily.sort_by(|a, b| b.chars().count().cmp(&a.chars().count()).then(a.cmp(b)));
        profily.dedup();

        let mut slova: Vec<(String, &'static str)> = Vec::new();
        for (skupina, cim) in [(pocitac, "<počítač>"), (domeny, "<doména>")] {
            slova.extend(skupina.iter().map(|n| (n.trim().to_string(), cim)));
        }
        let mut lide: Vec<String> = ucty.iter().map(|n| n.trim().to_string()).collect();
        for n in cela {
            lide.push(n.trim().to_string());
            // „Dvořák, Karel“ i „Karel Dvořák (Firma)“.
            let casti: Vec<&str> = n.split(|c: char| !c.is_alphabetic()).filter(|c| !c.is_empty()).collect();
            if casti.len() > 1 {
                for sp in ["", ".", "_", "-"] {
                    lide.push(casti.join(sp));
                }
                // Samotné příjmení prozradí totéž co celé jméno.
                lide.extend(casti.iter().filter(|c| c.chars().count() > 3).map(|c| c.to_string()));
            }
        }
        // V přezdívkách a jménech souborů bývají jména bez háčků.
        let hole: Vec<String> = lide.iter().map(|n| bez_diakritiky(n)).filter(|n| !lide.contains(n)).collect();
        slova.extend(lide.into_iter().chain(hole).map(|n| (n, "<uživatel>")));
        slova.retain(|(n, _)| {
            n.chars().count() >= 3 && !OBECNA.is_match(n) && !VESTAVENE.is_match(n)
        });
        // Nejdelší napřed, ať „Jan“ nesebere kus z „Jan Novak“.
        slova.sort_by_key(|(n, _)| std::cmp::Reverse(n.chars().count()));
        let jmena = slova
            .iter()
            .filter_map(|(n, cim)| Some((Regex::new(&format!("(?i){}", regex::escape(n))).ok()?, *cim)))
            .collect();
        Maska { profily, jmena, ..Default::default() }
    }

    /// Maska, která nic neskrývá.
    pub fn otevrena() -> Self {
        Maska { otevrena: true, ..Default::default() }
    }

    pub fn je_otevrena(&self) -> bool {
        self.otevrena
    }

    pub fn nastav_vlastni(&mut self, adresy: Option<Vec<IpAddr>>) {
        self.vlastni = adresy;
    }

    /// Místní konec spojení je vždycky vlastní adresa, i když ji výpis
    /// adaptérů zrovna nezná.
    pub fn mistni(&self, ip: &str) -> String {
        if self.otevrena || obecna_ip(ip) {
            sit(ip)
        } else {
            VLASTNI_IP.into()
        }
    }

    /// IPv6 mění koncovku každý den, ale první polovina ukazuje na tutéž
    /// domácnost, takže stačí ta.
    fn je_vlastni(&self, ip: IpAddr) -> bool {
        let ip = ip.to_canonical();
        self.vlastni.iter().flatten().any(|v| match (v.to_canonical(), ip) {
            (IpAddr::V6(v), IpAddr::V6(i)) if v.segments()[0] & 0xe000 == 0x2000 => v.segments()[..4] == i.segments()[..4],
            (v, i) => v == i,
        })
    }

    /// Volný text: příkazy, hlášení o pádech, jména zařízení.
    pub fn text(&self, vstup: &str) -> String {
        let je_verze = vstup.starts_with(VERZE);
        let strop = if vstup.starts_with(DLOUHY) { 14_000 } else { STROP_TEXTU };
        let mut s: String = vstup
            .chars()
            .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
            .collect();
        if self.otevrena {
            return orez(s, strop);
        }
        let ze_site = vstup.starts_with(SIT) && self.vlastni.is_some();
        if ze_site {
            if let Ok(ip) = s.split(['%', '/']).next().unwrap_or("").parse::<IpAddr>() {
                return if self.je_vlastni(ip) { VLASTNI_IP.into() } else { s };
            }
        }
        if !je_verze && !ze_site {
            s = MAC.replace_all(&s, |c: &Captures| maska_mac(&c[0])).into_owned();
            s = maska_ipv6(&s);
            s = maska_ipv4(&s);
        }
        s = SID.replace_all(&s, "S-1-5-21-<stroj>-$1").into_owned();
        s = SID_ENTRA.replace_all(&s, "S-1-12-1-<tenant>").into_owned();
        // Na obyčejnou cestu, ať na ni platí totéž.
        s = SOUBOR_URI.replace_all(&s, "$1:").into_owned();
        s = SOUBOR_URI_SIT.replace_all(&s, r"\\$1").into_owned();
        s = URL
            .replace_all(&s, |c: &Captures| {
                let zbytek = c.get(4).map_or("", |m| m.as_str());
                format!(
                    "{}://{}{}",
                    &c[1],
                    domena(&c[2]).unwrap_or_else(|| "<server>".into()),
                    if zbytek.len() > 1 { "/…" } else { zbytek }
                )
            })
            .into_owned();
        s = MAIL.replace_all(&s, "<e-mail>").into_owned();
        s = self.profily_v_cestach(&s);
        s = DOMOV.replace_all(&s, "${1}<uživatel>").into_owned();
        s = POCITAC.replace_all(&s, "${1}<počítač>${2}").into_owned();
        s = NET_USE.replace_all(&s, "${1}<skryto>").into_owned();
        s = cesty(&s);
        s = KLICE.replace_all(&s, "<skryto>").into_owned();
        s = NOSIC.replace_all(&s, "$1 <skryto>").into_owned();
        s = TAJNE_VOLBA.replace_all(&s, "${1}<skryto>").into_owned();
        s = TAJNE_ROVNA
            .replace_all(&s, |c: &Captures| {
                // „OsInfo[0].Key=vermaj“ v hlášení o pádu je název položky.
                if c[1].to_lowercase().starts_with(".key") && s[..c.get(0).map_or(0, |m| m.start())].ends_with(']') {
                    c[0].to_string()
                } else {
                    format!("{}<skryto>", &c[1])
                }
            })
            .into_owned();
        s = TAJNE_PREP.replace_all(&s, "${1}<skryto>").into_owned();
        s = kratka_hesla(&s);
        s = PRIHLASENI.replace_all(&s, "${1}<skryto>").into_owned();
        s = DLOUHY_KLIC.replace_all(&s, nahodny_klic).into_owned();
        for (vzor, cim) in &self.jmena {
            s = nahrad_slovo(&s, vzor, cim);
        }
        // Ořez až po masce: z useknutého jména by už nic nepoznala.
        orez(s, strop)
    }

    /// Cesta k něčemu, co je uživatelovo: zůstane disk a přípona.
    /// Programové složky zůstávají celé.
    pub fn kratka_cesta(&self, v: &str) -> String {
        if self.otevrena {
            return self.text(v);
        }
        CESTA
            .replace_all(&self.text(v), |c: &Captures| {
                let zbytek = &c[2];
                let casti = dily(zbytek);
                if bezpecna(&casti) || appdata(&casti) {
                    return c[0].to_string();
                }
                match pripona(zbytek) {
                    Some(p) => format!("{}…\\*{p}", &c[1]),
                    // Za lomítkem už je zkrácené „*.txt“.
                    None if zbytek.ends_with(['\\', '/']) => format!("{}…\\", &c[1]),
                    None => format!("{}…", &c[1]),
                }
            })
            .into_owned()
    }

    /// Projde celou odpověď. Klíče píše můstek sám; výjimkou jsou jen
    /// ty z JSONu od služby, a proto se maskují taky.
    pub fn hodnota(&self, v: Value) -> Value {
        match v {
            Value::String(s) => Value::String(self.text(&s)),
            Value::Array(a) => Value::Array(a.into_iter().map(|x| self.hodnota(x)).collect()),
            Value::Object(o) => Value::Object(
                o.into_iter()
                    .map(|(k, x)| (self.text(&k), self.hodnota(x)))
                    .collect(),
            ),
            x => x,
        }
    }

    /// Jméno profilové složky, i když má mezery. Rozhoduje znak za shodou:
    /// lomítko nebo uvozovka = je to celé jméno; jinak za cestou může být
    /// věta a zkusí se známá jména.
    fn profily_v_cestach(&self, s: &str) -> String {
        nahrad(s, &PROFIL, |c, za| {
            let (zaklad, zbytek) = (&c[1], &c[2]);
            let lc = zbytek.to_lowercase();
            if NEPROFILY.contains(&lc.as_str()) {
                return c[0].to_string();
            }
            if za.starts_with(['\\', '/', '"', '\'']) {
                return format!("{zaklad}<uživatel>");
            }
            for n in &self.profily {
                // Podle znaků, ne bajtů: malá písmena můžou mít jinou délku.
                let delka = n.chars().count();
                if lc.starts_with(n.as_str()) {
                    let dal: String = zbytek.chars().skip(delka).collect();
                    if dal.is_empty() || dal.starts_with(|z: char| !z.is_alphanumeric()) {
                        return format!("{zaklad}<uživatel>{dal}");
                    }
                }
            }
            match zbytek.find(char::is_whitespace) {
                Some(i) => format!("{zaklad}<uživatel>{}", &zbytek[i..]),
                None => format!("{zaklad}<uživatel>"),
            }
        })
    }
}

fn orez(mut s: String, strop: usize) -> String {
    if let Some((i, _)) = s.char_indices().nth(strop) {
        s.truncate(i);
        s.push('…');
    }
    s
}

/// Jako `replace_all`, ale náhrada vidí i text za shodou.
fn nahrad(s: &str, vzor: &Regex, f: impl Fn(&Captures, &str) -> String) -> String {
    let mut out = String::with_capacity(s.len());
    let mut od = 0;
    for c in vzor.captures_iter(s) {
        let Some(m) = c.get(0) else { continue };
        out.push_str(&s[od..m.start()]);
        out.push_str(&f(&c, &s[m.end()..]));
        od = m.end();
    }
    out.push_str(&s[od..]);
    out
}

/// Nahradí jméno jen jako celé slovo. Podtržítko slovo nekončí ani
/// nezačíná: „lwjgl_IVA“ se maskovat musí.
fn nahrad_slovo(s: &str, vzor: &Regex, cim: &str) -> String {
    let mut out = String::new();
    let (mut od, mut hledej) = (0, 0);
    while let Some(m) = vzor.find_at(s, hledej) {
        let pred = s[..m.start()].chars().next_back();
        let za = s[m.end()..].chars().next();
        // „Karel2“ a „KarelBackup“ jsou taky jméno, „Privat“ (IVA) ne.
        let dlouhe = m.as_str().chars().count() >= 4;
        let prvni = m.as_str().chars().next();
        let posledni = m.as_str().chars().next_back();
        let velke = |z: Option<char>| z.is_some_and(char::is_uppercase);
        let male = |z: Option<char>| z.is_some_and(char::is_lowercase);
        let cislo = |z: Option<char>| z.is_some_and(char::is_numeric);
        let hrana = |z: Option<char>| z.is_none_or(|z| !z.is_alphanumeric()) || (dlouhe && cislo(z));
        if (hrana(pred) || (dlouhe && male(pred) && velke(prvni)))
            && (hrana(za) || (dlouhe && male(posledni) && velke(za)))
        {
            out.push_str(&s[od..m.start()]);
            out.push_str(cim);
            od = m.end();
            hledej = m.end();
        } else {
            hledej = m.start() + s[m.start()..].chars().next().map_or(1, char::len_utf8);
        }
        if hledej >= s.len() {
            break;
        }
    }
    out.push_str(&s[od..]);
    out
}

fn maska_mac(m: &str) -> String {
    let p: Vec<&str> = m.split([':', '-']).collect();
    format!("{}:{}:{}:xx:xx:xx", p[0], p[1], p[2])
}

/// Adresy, které nikoho neidentifikují.
fn obecna_ip(s: &str) -> bool {
    matches!(s, "0.0.0.0" | "255.255.255.255" | "::" | "::1") || s.starts_with("127.")
}

fn maska_ipv4(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut od = 0;
    for c in IPV4.captures_iter(s) {
        let Some(m) = c.get(0) else { continue };
        let cislo = |i: usize| c[i].parse::<u16>().is_ok_and(|n| n <= 255);
        let pred = &s[..m.start()];
        let za = &s[m.end()..];
        // Pět a víc dílů není adresa.
        let delsi = (pred.ends_with('.') && pred[..pred.len() - 1].ends_with(|z: char| z.is_ascii_digit()))
            || (za.starts_with('.') && za[1..].starts_with(|z: char| z.is_ascii_digit()));
        let okno = pred.char_indices().rev().nth(39).map_or(0, |(i, _)| i);
        if !(1..=4).all(cislo) || delsi || obecna_ip(m.as_str()) || PRED_VERZI.is_match(&pred[okno..]) {
            continue;
        }
        out.push_str(&s[od..m.start()]);
        out.push_str(&format!("{}.{}.x.x", &c[1], &c[2]));
        od = m.end();
    }
    out.push_str(&s[od..]);
    out
}

/// IPv6 se hledá jako souvislý shluk hex znaků a dvojteček, o kterém
/// rozhodne parser. Čas 18:04:12 neprojde, zkrácené zápisy ano.
fn maska_ipv6(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut od = 0;
    for m in IPV6.find_iter(s) {
        let (mut a, mut b) = (m.start(), m.end());
        // „IPv6:fe80::1“ — kus slova před adresou do ní nepatří.
        if s[..a].ends_with(|z: char| z.is_alphanumeric() || z == '_') {
            match s[a..b].find(':') {
                Some(i) => a += i + 1,
                None => continue,
            }
        }
        while b > a && s[a..b].ends_with('.') {
            b -= 1;
        }
        if s[a..b].ends_with(':') && !s[a..b].ends_with("::") {
            b -= 1;
        }
        let k = &s[a..b];
        // Za hotovou maskou („fe80::…“) už nic k maskování není.
        if k.parse::<Ipv6Addr>().is_err() || obecna_ip(k) || s[b..].starts_with('…') {
            continue;
        }
        let mut casti = k.split(':');
        out.push_str(&s[od..a]);
        out.push_str(&format!(
            "{}:{}:…",
            casti.next().unwrap_or(""),
            casti.next().unwrap_or("")
        ));
        od = b;
    }
    out.push_str(&s[od..]);
    out
}

fn pripona(s: &str) -> Option<&str> {
    let jmeno = s.rsplit(['\\', '/']).next()?;
    PRIPONA.find_iter(jmeno).last().map(|m| m.as_str())
}

fn kratka_hesla(s: &str) -> String {
    let s = ULOHA_HESLO.replace_all(s, "${1}<skryto>");
    s.split_inclusive('\n')
        .map(|radek| {
            let Some(od) = S_HESLEM.find(radek).map(|m| m.start()) else { return radek.to_string() };
            // „-u“ může stát i až za heslem; nástroj je vždycky před ním.
            let od = if radek[od..].trim_start().starts_with('-') { 0 } else { od };
            let nove = KRATKE_HESLO.replace_all(&radek[od..], |c: &Captures| {
                // Samotné číslo je port. Zákryt už skrytého nic nemění.
                let cislo = c.get(2).is_some_and(|m| m.as_str().trim().is_empty()) && c[3].bytes().all(|b| b.is_ascii_digit());
                let kratke = c.get(2).is_none() && c[3].chars().count() < 3;
                if cislo || kratke {
                    c[0].to_string()
                } else {
                    format!("{}{}<skryto>", &c[1], c.get(2).map_or("", |m| m.as_str()))
                }
            });
            format!("{}{nove}", &radek[..od])
        })
        .collect()
}

/// Dlouhý shluk velkých, malých písmen a číslic bývá klíč.
fn nahodny_klic(c: &Captures) -> String {
    let t = &c[0];
    let ma = |f: fn(&u8) -> bool| t.bytes().filter(f).count() >= 3;
    if ma(u8::is_ascii_uppercase) && ma(u8::is_ascii_lowercase) && ma(u8::is_ascii_digit) {
        "<skryto>".into()
    } else {
        t.to_string()
    }
}

fn bez_diakritiky(s: &str) -> String {
    const S: &str = "áäàâãåčćçďéěèêëíìîïľĺłňńñóôöòõřŕšśťúůüùûýÿžźżÁÄÀÂÃÅČĆÇĎÉĚÈÊËÍÌÎÏĽĹŁŇŃÑÓÔÖÒÕŘŔŠŚŤÚŮÜÙÛÝŽŹŻ";
    const B: &str = "aaaaaacccdeeeeeiiiilllnnnooooorrsstuuuuuyyzzzAAAAAACCCDEEEEEIIIILLLNNNOOOOORRSSTUUUUUYZZZ";
    s.chars()
        .map(|c| S.chars().position(|x| x == c).and_then(|i| B.chars().nth(i)).unwrap_or(c))
        .collect()
}

const LOMITKA: [char; 2] = ['\\', '/'];

fn dily(cesta: &str) -> Vec<&str> {
    cesta.split(LOMITKA).filter(|x| !x.is_empty()).collect()
}

/// Složky, které pojmenovaly Windows nebo instalátor, ne člověk.
fn bezpecna(d: &[&str]) -> bool {
    const KORENY: [&str; 13] = [
        "windows", "program files", "program files (x86)", "programdata", "steam", "steamlibrary",
        "battle.net", "epic games", "riot games", "xboxgames", "windowsapps", "msys64", "cygwin64",
    ];
    let Some(prvni) = d.first().map(|x| x.to_lowercase()) else { return false };
    !d.contains(&"..")
        && (KORENY.contains(&prvni.as_str())
            || prvni.starts_with("progra~")
            || d.windows(2).any(|w| w[0].eq_ignore_ascii_case("steamapps") && w[1].eq_ignore_ascii_case("common")))
}

/// „Users\<kdokoliv>\AppData\…“ (nebo skrytá složka nástroje).
fn appdata(d: &[&str]) -> bool {
    d.len() > 2
        && !d.contains(&"..")
        && d[0].eq_ignore_ascii_case("users")
        && (d[2].eq_ignore_ascii_case("appdata") || slozka_nastroje(d[2]))
}

/// Skryté složky vývojářských nástrojů. Ostatní („.claude\projects\D--Klient“)
/// můžou nést jména projektů.
fn slozka_nastroje(jmeno: &str) -> bool {
    const ZNAME: [&str; 18] = [
        ".cargo", ".rustup", ".nuget", ".bun", ".vscode", ".dotnet", ".gradle", ".m2", ".npm", ".nvm", ".pyenv",
        ".deno", ".local", ".cache", ".android", ".docker", ".volta", ".pub-cache",
    ];
    ZNAME.contains(&jmeno.to_lowercase().as_str())
}

/// Jméno téhle složky je jméno programu, ne něco uživatelova.
pub fn verejna_slozka(cesta: &str) -> bool {
    let d = dily(cesta);
    d.first().is_some_and(|x| x.ends_with(':')) && (bezpecna(&d[1..]) || appdata(&d[1..]))
}

/// Zástupce pojmenovaný po dokumentu („Smlouva Novák.docx“).
pub fn jmeno_dokumentu(jmeno: &str) -> bool {
    DOKUMENT.is_match(jmeno)
}

/// Zkrátí každou cestu v textu a u programů i parametry, které vypadají
/// jako cesta. Zůstane disk, programové složky, jméno programu a přípona.
fn cesty(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let (mut od, mut hledej, mut za_programem) = (0, 0, false);
    while let Some(c) = KOREN.captures_at(s, hledej) {
        let Some(m) = c.get(0) else { break };
        if !zacatek_cesty(s, &c, m.start()) {
            hledej = m.start() + s[m.start()..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        mezi_cestami(&mut out, &s[od..m.start()], &mut za_programem);
        let konec = konec_cesty(s, m.end(), s[..m.start()].chars().next_back());
        let beh = &s[m.end()..konec];
        let program = konec_programu(beh);
        let (cesta, parametry) = beh.split_at(program.unwrap_or(beh.len()));
        out.push_str(&zkrat(&c, cesta));
        out.push_str(&zkrat_parametry(parametry));
        // Až do konce řádku: druhá cesta příkaz nekončí.
        za_programem |= program.is_some();
        od = konec;
        hledej = konec;
    }
    mezi_cestami(&mut out, &s[od..], &mut za_programem);
    out
}

fn zacatek_cesty(s: &str, c: &Captures, od: usize) -> bool {
    let pred = s[..od].chars().next_back();
    if c.name("unc").is_some() {
        // Uprostřed cesty jsou dvě lomítka jen zápis jednoho.
        let za_znackou = ZNACKY.iter().any(|z| s[..od].ends_with(z));
        // „C:\\x“ je jedna cesta, „Cesta:\\NAS\x“ ne.
        let disk = {
            let mut z = s[..od].chars().rev();
            z.next() == Some(':') && z.next().is_some_and(char::is_alphabetic) && z.next().is_none_or(|z| !z.is_alphanumeric())
        };
        return !za_znackou && !disk && pred.is_none_or(|z| z.is_whitespace() || "\"'=(,;[>|:„“`".contains(z));
    }
    // Za písmenem nestojí disk („https:/“) ani vlnovka („PROGRA~1“).
    if s[od..].starts_with(['\\', '/']) || pred.is_none_or(|z| !z.is_alphanumeric()) {
        return true;
    }
    // Volba slepená s cestou: „-oD:\Klienti“.
    let slovo = s[..od].rsplit(char::is_whitespace).next().unwrap_or("");
    // („/log:\\NAS“ je server, ne disk G.)
    s[od..].get(1..3) == Some(":\\") && !s[od + 3..].starts_with('\\') && slovo.starts_with(['-', '/']) && !slovo[1..].contains(LOMITKA)
}

/// Kam až cesta sahá: k uvozovce, konci řádku, značce nebo další cestě.
/// Mezera ji nekončí, takže s ní zmizí i věta za ní; radši víc než míň.
fn konec_cesty(s: &str, od: usize, pred: Option<char>) -> usize {
    // Nejdřív další cesta: hledat uvozovku až do konce textu u každé
    // cesty by u dlouhého výpisu trvalo vteřiny.
    let mut konec = s.len();
    let mut hledej = od;
    while let Some(c) = KOREN.captures_at(s, hledej) {
        let Some(m) = c.get(0) else { break };
        // „\home\…“ uvnitř cesty je její kus, ne nová cesta.
        let uvnitr = c.name("prof").is_some() && m.as_str().starts_with(LOMITKA);
        if m.start() > od && !uvnitr && zacatek_cesty(s, &c, m.start()) {
            konec = m.start();
            break;
        }
        hledej = m.start() + s[m.start()..].chars().next().map_or(1, char::len_utf8);
    }
    let mut i = od;
    while let Some(z) = s[i..konec].chars().next() {
        if let Some(n) = delka_znacky(&s[i..konec]) {
            i += n;
            continue;
        }
        if "\"<>|\r\n\t".contains(z) || (z == '\'' && pred == Some('\'')) || s[i..].starts_with("&quot;") {
            return i;
        }
        i += z.len_utf8();
    }
    konec
}

const ZNACKY: [&str; 8] =
    ["<uživatel>", "<server>", "<skryto>", "<počítač>", "<e-mail>", "<stroj>", "<tenant>", "<doména>"];

/// Délka vlastní náhrady („<uživatel>“) na začátku textu.
fn delka_znacky(s: &str) -> Option<usize> {
    ZNACKY
        .iter()
        .find(|z| s.starts_with(**z))
        .map(|z| z.len())
}

/// Kde v cestě končí jméno programu a začínají parametry.
fn konec_programu(s: &str) -> Option<usize> {
    PROGRAM.find_iter(s).map(|m| m.end()).find(|&k| {
        let mut za = s[k..].chars();
        match za.next() {
            None => true,
            // „x.exe.config“ a složka „x.exe\“ programem nejsou.
            Some('.') => za.next().is_none_or(|z| !z.is_alphanumeric()),
            Some(z) => !z.is_alphanumeric() && !"\\/_-".contains(z),
        }
    })
}

fn mezi_cestami(out: &mut String, t: &str, za_programem: &mut bool) {
    // Příkaz bez cesty k programu („cmd.exe /c Klienti\zaloha.bat“).
    let mut t = t;
    if !*za_programem {
        // „…chybí node.exe. Další věta“ příkaz není.
        let prikaz = |i: &usize| t[*i..].chars().next().is_none_or(|z| z.is_whitespace() || z == '"');
        let Some(i) = konec_programu(t).filter(prikaz) else {
            out.push_str(t);
            return;
        };
        out.push_str(&t[..i]);
        t = &t[i..];
        *za_programem = true;
    }
    let konec = t
        .char_indices()
        .find(|(i, z)| *z == '\n' || (*z == '<' && delka_znacky(&t[*i..]).is_none()))
        .map(|(i, _)| i);
    if konec.is_some() {
        *za_programem = false;
    }
    let (parametry, zbytek) = t.split_at(konec.unwrap_or(t.len()));
    out.push_str(&zkrat_parametry(parametry));
    if !zbytek.is_empty() {
        // Další řádek může být další příkaz.
        let hlava = zbytek.chars().next().map_or(0, char::len_utf8);
        out.push_str(&zbytek[..hlava]);
        mezi_cestami(out, &zbytek[hlava..], za_programem);
    }
}

/// Parametry programu: přepínače zůstanou, relativní cesta k souboru ne.
fn zkrat_parametry(t: &str) -> String {
    let cesta = |w: &str| !w.contains("://") && (w.contains('\\') || LOMITKO_V_SLOVE.is_match(w));
    let mut out = String::with_capacity(t.len());
    let mut od = 0;
    // Slova bez přepínače k sobě patří: „Klient Svoboda\skript.py“.
    let mut skupina: Option<(usize, usize)> = None;
    let zavri = |out: &mut String, sk: &mut Option<(usize, usize)>, od: &mut usize| {
        if let Some((a, b)) = sk.take() {
            let kus = &t[a..b];
            if kus.split_whitespace().any(cesta) || DOKUMENT.is_match(kus) || SKRIPT.is_match(kus) {
                out.push_str(&t[*od..a]);
                out.push('…');
                out.push_str(pripona(&t[a..b]).unwrap_or(""));
                *od = b;
            }
        }
    };
    for m in SLOVO.find_iter(t) {
        let w = m.as_str();
        let prepinac = w.starts_with('-') || (w.starts_with('/') && !w[1..].contains(LOMITKA));
        if prepinac {
            zavri(&mut out, &mut skupina, &mut od);
            if cesta(w) {
                let hodnota = w.find(['=', ':']).map_or(0, |i| i + 1);
                out.push_str(&t[od..m.start() + hodnota]);
                out.push('…');
                od = m.end();
            }
        } else if !w.chars().any(char::is_alphanumeric) {
            zavri(&mut out, &mut skupina, &mut od);
        } else {
            skupina = Some((skupina.map_or(m.start(), |s| s.0), m.end()));
        }
    }
    zavri(&mut out, &mut skupina, &mut od);
    out.push_str(&t[od..]);
    out
}

/// Jméno souboru, které smí ven, jinak jen „*.přípona“ (nebo nic).
fn posledni_dil(jmeno: &str, zastupce: bool) -> Option<String> {
    let program = BINARKA.is_match(jmeno) || (zastupce && jmeno.to_lowercase().ends_with(".lnk"));
    if program && !DOKUMENT.is_match(jmeno) {
        return Some(jmeno.to_string());
    }
    pripona(jmeno).map(|p| format!("*{p}"))
}

fn zkrat(c: &Captures, cesta: &str) -> String {
    let (koren, cesta) = match (c.name("unc"), c.name("srv")) {
        (Some(u), Some(_)) => {
            let lom = cesta.len() - cesta.trim_start_matches(LOMITKA).len();
            (format!("{}<server>{}", u.as_str(), &cesta[..lom]), &cesta[lom..])
        }
        _ => (c[0].to_string(), cesta),
    };
    let sep = {
        let bez = koren.trim_end_matches(LOMITKA);
        if bez.len() == koren.len() { "\\" } else { &koren[bez.len()..] }
    };
    let cele = format!("{koren}{cesta}");
    let d = dily(cesta);
    let Some(posledni) = d.last() else { return cele };
    if cesta.starts_with(char::is_whitespace) && !cesta.contains(LOMITKA) {
        return cele;
    }
    if c.name("prof").is_some() {
        return zkrat_profil(&koren, &d, sep, &cele);
    }
    if c.name("disk").is_some() {
        if bezpecna(&d) {
            return cele;
        }
        if d[0].eq_ignore_ascii_case("users") {
            let Some(kdo) = d.get(1) else { return cele };
            let cizi = NEPROFILY.contains(&kdo.to_lowercase().as_str());
            if d.len() == 2 && (cizi || kdo.starts_with("<uživatel>")) {
                return cele;
            }
            if kdo.starts_with("<uživatel>") {
                return zkrat_profil(&format!("{koren}{}{sep}<uživatel>{sep}", d[0]), &d[2..], sep, &cele);
            }
            if cizi {
                return if kdo.eq_ignore_ascii_case("all users") && !d.contains(&"..") {
                    cele
                } else {
                    zkrat_profil(&format!("{koren}{}{sep}{kdo}{sep}", d[0]), &d[2..], sep, &cele)
                };
            }
        }
    }
    match posledni_dil(posledni, false) {
        Some(p) if d.len() == 1 && !p.starts_with('*') => format!("{koren}{p}"),
        Some(p) => format!("{koren}…{sep}{p}"),
        None => format!("{koren}…"),
    }
}

/// Za profilem zůstane jen složka, kterou pojmenovaly Windows, a program.
fn zkrat_profil(zaklad: &str, d: &[&str], sep: &str, cele: &str) -> String {
    let (Some(prvni), Some(posledni)) = (d.first(), d.last()) else { return cele.to_string() };
    let lc = prvni.trim().to_lowercase();
    if (lc == "appdata" || slozka_nastroje(&lc)) && !d.contains(&"..") {
        // „…\Recent\Smlouva.docx.lnk“
        return match DOKUMENT.is_match(posledni).then(|| cele.rfind(posledni)).flatten() {
            Some(i) => format!("{}*{}", &cele[..i], pripona(posledni).unwrap_or("")),
            None => cele.to_string(),
        };
    }
    let verejny = zaklad.to_lowercase().contains("public");
    let konec = posledni_dil(posledni, verejny);
    let zname = ZNAME_SLOZKY.contains(&lc.as_str()) || (lc.starts_with('.') && lc.len() > 2);
    if d.len() == 1 {
        return match konec {
            _ if zname => format!("{zaklad}{prvni}"),
            Some(k) if !k.starts_with('*') => format!("{zaklad}{k}"),
            Some(k) => format!("{zaklad}…{}", &k[1..]),
            None => format!("{zaklad}…"),
        };
    }
    let slozka = if lc.starts_with("onedrive") {
        "OneDrive"
    } else if zname {
        prvni
    } else {
        "…"
    };
    let stred = if d.len() > 2 { format!("…{sep}") } else { String::new() };
    match konec {
        Some(k) => format!("{zaklad}{slozka}{sep}{stred}{k}"),
        None => format!("{zaklad}{slozka}{sep}…"),
    }
}

/// Server → hlavní doména („cache.google.com“ → „google.com“).
/// None = není co říct (adresa místo jména, prázdno).
pub fn domena(jmeno: &str) -> Option<String> {
    let j = jmeno.trim().trim_end_matches('.').to_lowercase();
    if j.is_empty() || j.chars().all(|c| c.is_ascii_hexdigit() || c == '.' || c == ':') {
        return None;
    }
    let d: Vec<&str> = j.split('.').collect();
    let posledni = d[d.len() - 1];
    if d.len() < 2
        || ["local", "lan", "home", "localdomain", "internal", "box", "arpa", "corp"].contains(&posledni)
    {
        return Some("(zařízení v místní síti)".into());
    }
    let dvojita = posledni.len() == 2
        && ["co", "com", "net", "org", "gov", "edu", "ac", "or", "ne", "go", "gob"]
            .contains(&d[d.len() - 2]);
    let n = if dvojita { 3 } else { 2 };
    Some(d[d.len().saturating_sub(n)..].join("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    fn m() -> Maska {
        Maska::nova(&v(&["Jan Novak", "IVA"]), &v(&["Karel Dvořák"]), &v(&["HERNI-STROJ"]), &v(&["FIRMA"]))
    }

    #[test]
    fn profil_se_maskuje_jako_v_zaznamu() {
        let m = m();
        for (vstup, ma_byt) in [
            (
                r"C:\Users\Jan Novak\AppData\Roaming\Spotify\Spotify.exe --autostart",
                r"C:\Users\<uživatel>\AppData\Roaming\Spotify\Spotify.exe --autostart",
            ),
            (
                r#""C:\Users\Jan Novak\AppData\Local\Discord\Update.exe""#,
                r#""C:\Users\<uživatel>\AppData\Local\Discord\Update.exe""#,
            ),
            (
                r"C:/Users/IVA/AppData/Roaming\Movavi\x.exe",
                r"C:/Users/<uživatel>/AppData/Roaming\Movavi\x.exe",
            ),
            (r"\\server\Users\Jan Novak\sdilene\x.exe", r"\\<server>\…\x.exe"),
            (r"C:\Users\Neznamy Ucet\x.exe", r"C:\Users\<uživatel>\x.exe"),
            (r"C:\Users\All Users\Microsoft\x.exe", r"C:\Users\All Users\Microsoft\x.exe"),
            (r"C:\Users\Public\Desktop\x.lnk", r"C:\Users\Public\Desktop\x.lnk"),
            (
                r"C:\Users\IVA je spatne nastavena",
                r"C:\Users\<uživatel> je spatne nastavena",
            ),
            (r"C:\\Users\\Jan Novak\\x.exe", r"C:\\Users\\<uživatel>\\x.exe"),
            (r"C:\USERS\JAN NOVAK\x.exe", r"C:\USERS\<uživatel>\x.exe"),
            ("/c/Users/IVA/.cargo/bin/x", "/c/Users/<uživatel>/.cargo/bin/x"),
            (r"\\wsl$\Ubuntu\home\honza\x", r"\\<server>\…"),
        ] {
            assert_eq!(m.text(vstup), ma_byt, "{vstup}");
        }
    }

    #[test]
    fn osobni_slozky_a_dokumenty() {
        let m = m();
        for (vstup, ma_byt) in [
            (r"C:\Users\IVA\Desktop\Klient X\smlouva.docx", r"C:\Users\<uživatel>\Desktop\…\*.docx"),
            (r"C:\Users\IVA\Desktop\Výpověď.docx", r"C:\Users\<uživatel>\Desktop\*.docx"),
            (r"C:\Users\IVA\Tajný projekt\bin\app.exe", r"C:\Users\<uživatel>\…\…\app.exe"),
            (r"C:\Users\IVA\OneDrive - Firma s.r.o\a\b.xlsx", r"C:\Users\<uživatel>\OneDrive\…\*.xlsx"),
            (r"C:\Users\IVA\deník.txt", r"C:\Users\<uživatel>\….txt"),
            (r"C:\Users\IVA\Downloads\Setup.exe /S", r"C:\Users\<uživatel>\Downloads\Setup.exe /S"),
        ] {
            assert_eq!(m.text(vstup), ma_byt, "{vstup}");
        }
        assert_eq!(m.kratka_cesta(r"D:\Rozvod\seznam.xlsx"), r"D:\…\*.xlsx");
        assert_eq!(m.kratka_cesta(r"D:\Rozvod\seznam"), r"D:\…");
        assert_eq!(m.kratka_cesta(r"C:\Program Files\Git\git.exe"), r"C:\Program Files\Git\git.exe");
        assert_eq!(m.kratka_cesta(r"C:\Users\IVA\Desktop\x\y.txt"), r"C:\…\*.txt");
    }

    #[test]
    fn adresy_verze_a_casy() {
        let m = m();
        for (vstup, ma_byt) in [
            ("spadlo v 18:04:12, verze 1.0.9.164", "spadlo v 18:04:12, verze 1.0.9.164"),
            ("Verze modulu: 2.1.0.12", "Verze modulu: 2.1.0.12"),
            (r#"{"app_version":"1.2.3.4"}"#, r#"{"app_version":"1.2.3.4"}"#),
            ("spojení na 192.168.1.20 selhalo", "spojení na 192.168.x.x selhalo"),
            ("MAC 9C-6B-00-12-34-56", "MAC 9C:6B:00:xx:xx:xx"),
            ("adresa fe80::1c2d:3e4f:5a6b:7c8d%12", "adresa fe80::…%12"),
            ("z 2001:db8:85a3::8a2e:370:7334 port 443", "z 2001:db8:… port 443"),
            ("2001:0db8:85a3:0000:0000:8a2e:0370:7334", "2001:0db8:…"),
            ("naslouchá na :: a ::1", "naslouchá na :: a ::1"),
            ("connect to 2001:db8:85a3::8a2e:370:7334: timed out", "connect to 2001:db8:…: timed out"),
            ("IPv6:fe80::1c2d:3e4f:5a6b:7c8d", "IPv6:fe80::…"),
            ("conversion 192.168.1.20 failed", "conversion 192.168.x.x failed"),
            ("konverze 10.1.2.3", "konverze 10.1.x.x"),
            ("10.1.2.3:443", "10.1.x.x:443"),
            ("::ffff:10.1.2.3", "::…"),
            ("127.0.0.1 a 0.0.0.0", "127.0.0.1 a 0.0.0.0"),
            ("člen S-1-12-1-1234567890-123456789-987654321-1122334455", "člen S-1-12-1-<tenant>"),
            ("účet S-1-5-21-111-222-333-1001", "účet S-1-5-21-<stroj>-1001"),
        ] {
            let je = m.text(vstup);
            assert_eq!(je, ma_byt, "{vstup}");
            assert_eq!(m.text(&je), ma_byt, "podruhé: {vstup}");
        }
        assert_eq!(m.text(&verze("10.0.19041.1")), "10.0.19041.1");
        assert_eq!(m.text(&verze("2.1.0.12")), "2.1.0.12");
        // Výjimku nedostane text, který jako verze nevypadá.
        assert_eq!(m.text(&verze("připojeno k 10.1.2.3")), "připojeno k 10.1.x.x");
    }

    #[test]
    fn jmena_lidi_pocitace_a_tajemstvi() {
        let m = m();
        for (vstup, ma_byt) in [
            ("lwjgl_IVA", "lwjgl_<uživatel>"),
            ("Roblox Player for iva", "Roblox Player for <uživatel>"),
            ("PRIVATE a Privat", "PRIVATE a Privat"),
            ("herni-stroj\\iva", "<počítač>\\<uživatel>"),
            ("volal KAREL DVOŘÁK", "volal <uživatel>"),
            ("karel.dvořák", "<uživatel>"),
            ("složka Dvořák", "složka <uživatel>"),
            ("piš na jan@example.co.uk hned", "piš na <e-mail> hned"),
            ("x.exe --token abc123 -v", "x.exe --token <skryto> -v"),
            ("password=\"tajne heslo\" dal", "password=<skryto> dal"),
            ("https://jan:heslo@git.example.com/a", "https://example.com/…"),
            ("https://cdn.example.com/a?u=jan", "https://example.com/…"),
            ("Authorization: Bearer abcdefghijkl", "Authorization: Bearer <skryto>"),
            ("klíč ghp_abcdefghijklmnopqrstuvwx", "klíč <skryto>"),
        ] {
            assert_eq!(m.text(vstup), ma_byt, "{vstup}");
        }
    }

    /// Nálezy z kontroly soukromí: co dřív prošlo.
    #[test]
    fn cesty_mimo_profil() {
        let m = m();
        for (vstup, ma_byt) in [
            (
                r#""D:\Klienti\Rozvod Svoboda\agent.exe" --config "D:\Klienti\Rozvod Svoboda\dopis.docx""#,
                r#""D:\…\agent.exe" --config "D:\…\*.docx""#,
            ),
            ("Modul: D:\\Projekty\\TajnyKlient\\bin\\core.dll\nKód: 5", "Modul: D:\\…\\core.dll\nKód: 5"),
            (r"\\NAS-DOMA\Rodina\Rozvod\zaloha.bat", r"\\<server>\…\*.bat"),
            (r"\\nas.firma.cz\Rodina", r"\\<server>\…"),
            (r"připojeno k \\NAS-DOMA", r"připojeno k \\<server>"),
            (r"\\?\UNC\NAS-DOMA\Rodina\x.docx", r"\\?\UNC\<server>\…\*.docx"),
            (r"\\?\D:\Rozvod\x.docx", r"\\?\D:\…\*.docx"),
            (r"%USERPROFILE%\Documents\Klient Svoboda\sync.bat", r"%USERPROFILE%\Documents\…\*.bat"),
            (r"%OneDrive%\Klient\a.xlsx", r"%OneDrive%\…\*.xlsx"),
            (
                r"\Device\HarddiskVolume3\Users\IVA\Documents\Klient Svoboda\x.docx",
                r"\Device\HarddiskVolume3\Users\<uživatel>\Documents\…\*.docx",
            ),
            (r"C:\Users\IVA\Projects\klientsvoboda.com\smlouva.docx", r"C:\Users\<uživatel>\…\…\*.docx"),
            (r"C:\Users\IVA\scripts\py.exe Klient Svoboda\skript.py", r"C:\Users\<uživatel>\…\py.exe ….py"),
            (r"C:\Users\IVA\scripts\py.exe -m x --cfg=klient\a.ini", r"C:\Users\<uživatel>\…\py.exe -m x --cfg=…"),
            (r"C:\Users\IVA\scripts\sync.bat E:\Rozvod\dopis.docx", r"C:\Users\<uživatel>\…\*.bat E:\…\*.docx"),
            (r"C:\Program Files\App\a.exe D:\Rozvod\dopis.docx", r"C:\Program Files\App\a.exe D:\…\*.docx"),
            (r"C:\Program Files\..\Rozvod\a.docx", r"C:\…\*.docx"),
            (r"D:\SteamLibrary\steamapps\common\Lethal Company\hra.exe", r"D:\SteamLibrary\steamapps\common\Lethal Company\hra.exe"),
            (r"D:\Hry\Lethal Company\hra.exe -w", r"D:\…\hra.exe -w"),
            (r"C:\WINDOWS\system32\svchost.exe -k netsvcs -p", r"C:\WINDOWS\system32\svchost.exe -k netsvcs -p"),
            (r"C:\Users\IVA\AppData\Roaming\Microsoft\Windows\Recent\Smlouva S.docx.lnk", r"C:\Users\<uživatel>\AppData\Roaming\Microsoft\Windows\Recent\*.lnk"),
            (r"C:\Users\Public\Documents\Klient\x.txt", r"C:\Users\Public\Documents\…\*.txt"),
            (r"D:\Klient\soubor.docx je poškozen, x.exe spadl", r"D:\…\*.exe spadl"),
            (r"D:\ je plný", r"D:\ je plný"),
            (
                r#""C:\Python312\python.exe" "D:\Skripty\zaloha.py" "Klient Svoboda\data" --out Rozvod\Svoboda.csv"#,
                r#""C:\…\python.exe" "D:\…\*.py" … --out ….csv"#,
            ),
            (r"cmd.exe /c Klienti\Svoboda\zaloha.bat", r"cmd.exe /c ….bat"),
            ("a.exe -x\nb.exe Klient\\c.txt", "a.exe -x\nb.exe ….txt"),
            (r#"powershell.exe -File "Klient Svoboda\zaloha.ps1""#, r"powershell.exe -File ….ps1"),
            (r"7z.exe a zaloha.7z -oD:\Klienti\Svoboda", r"7z.exe ….7z -oD:\…"),
            (r"backup.exe /log:\\NAS-DOMA\Rodina\Rozvod\x.log", r"backup.exe /log:\\<server>\…\*.log"),
            (r"Cesta:\\NAS-DOMA\Rodina\Rozvod\x.docx", r"Cesta:\\<server>\…\*.docx"),
            (
                r#""C:\Program Files\VS Code\Code.exe" --folder-uri "file:///d%3A/Klienti/Rozvod%20Svoboda""#,
                r#""C:\Program Files\VS Code\Code.exe" --folder-uri "d:/…""#,
            ),
            (r"file://nas/Rodina/x.docx", r"\\<server>/…/*.docx"),
            (
                r#""C:\Program Files\Office\WINWORD.EXE" /n "Rozvod Svoboda.docx""#,
                r#""C:\Program Files\Office\WINWORD.EXE" /n ….docx"#,
            ),
            (r"C:\Users\IVA\.claude\projects\D--Klienti-Svoboda", r"C:\Users\<uživatel>\.claude\…"),
            (r"C:\Users\IVA\.cargo\bin\x.exe", r"C:\Users\<uživatel>\.cargo\bin\x.exe"),
            ("javaw.exe se ukončil: program si přepsal paměť.", "javaw.exe se ukončil: program si přepsal paměť."),
            (r"D:\", r"D:\"),
            (r"<Data>D:\Rozvod\x.docx</Data><Data>5</Data>", r"<Data>D:\…\*.docx</Data><Data>5</Data>"),
            ("<Computer>JINE-JMENO.firma.cz</Computer>", "<Computer><počítač></Computer>"),
            (r"HKU\S-1-5-21-1-2-3-1001_Classes", r"HKU\S-1-5-21-<stroj>-1001_Classes"),
            ("UserS-1-5-21-1-2-3-1001Core", "UserS-1-5-21-<stroj>-1001Core"),
        ] {
            let je = m.text(vstup);
            assert_eq!(je, ma_byt, "{vstup}");
            assert_eq!(m.text(&je), ma_byt, "podruhé: {vstup}");
        }
        assert!(verejna_slozka(r"c:\program files\x") && verejna_slozka(r"c:\users\iva\appdata\local\x"));
        assert!(!verejna_slozka(r"d:\klienti\svoboda") && !verejna_slozka("klienti"));
    }

    #[test]
    fn tajne_parametry_vsech_tvaru() {
        let m = m();
        for vstup in [
            "x.exe --pass Tajne123", "x.exe --pass=Tajne123", "x.exe /pass:Tajne123", "x.exe /password Tajne123",
            "plink.exe -pw Tajne123 -v", r"net use Z: \\192.168.1.5\Rodina Tajne123 /user:sef", "curl -u sef:Tajne123 x",
            "-Password 'Moje Tajne123 heslo'", "Password=ab;Tajne123;x", r#"{\"password\":\"Tajne123\"}"#,
            "password&quot;:&quot;Tajne123&quot;", "STRIPE_KEY=Tajne123", "--private-key Tajne123", "--key Tajne123",
            "--pin Tajne123", "sk_live_Tajne123abc", "--user Tajne123", "/user:Tajne123",
            "x AbCdEfGh1234567890AbCdEfGh1234567890Tajne123xyz", "DB_PASS=Tajne123", "psql://sef:Tajne123@db.firma.cz/x",
            "sqlcmd.exe -S SQL01 -U sa -P Tajne123", r"psexec.exe \\SRV01 -u sef -p Tajne123 cmd", "mysqldump.exe -u root -pTajne123 db",
            "schtasks /create /ru sef /rp Tajne123", "7z.exe a z.7z -pTajne123", "x.exe -p Tajne123 -u sef",
            "x.exe --password=Taj,Tajne123", "x.exe --password=Taj&Tajne123", r#"x.exe --password="Taj\"Tajne123""#,
        ] {
            let je = m.text(vstup);
            assert!(!je.contains("Tajne123") && !je.contains("heslo'"), "{vstup} -> {je}");
            assert_eq!(m.text(&je), je, "podruhé: {vstup}");
        }
        for vstup in ["monkey: banana", "svchost.exe -k LocalService", "kopíruje se --keyboard cs", "bypass: ano",
            "svchost.exe -k netsvcs -p", "x.exe -p 30000", "ssh.exe -u -p 22", "OsInfo[0].Key=vermaj",
            "Sig[1].Name=Application Version\nSig[1].Value=2.1.0.12", "<Data>hra.exe</Data><Data>2.1.0.12</Data>",
            "  0x00007ff812340000    123456  2.1.0.12         core.dll"] {
            assert_eq!(m.text(vstup), vstup);
        }
    }

    #[test]
    fn jmena_v_beznych_podobach() {
        let m = Maska::nova(&v(&["karel"]), &v(&["Dvořák, Karel"]), &[], &[]);
        for vstup in ["zaloha-dvorak", "k.dvorak", "KarelBackup", "Karel2", "zaloha Dvořák", "mujKarel"] {
            assert!(m.text(vstup).contains("<uživatel>"), "{vstup} -> {}", m.text(vstup));
        }
        assert_eq!(m.text("karelova"), "karelova");
        assert_eq!(bez_diakritiky("Žluťoučký kůň ÁÝŻ"), "Zlutoucky kun AYZ");
    }

    #[test]
    fn v_siti_se_skryva_jen_vlastni_adresa() {
        let mut m = m();
        // Dokud se vlastní adresy neznají, zkracuje se všechno.
        assert_eq!(m.text(&sit("93.184.216.34")), "93.184.x.x");
        m.nastav_vlastni(Some(["192.168.1.20", "2001:db8:1:2::5", "fe80::1"].map(|a| a.parse().unwrap()).to_vec()));
        for a in ["93.184.216.34", "192.168.1.1", "2001:db8:9::1", "fe80::2", "AA:BB:CC:DD:EE:FF", "a.b.cache.google.com", "1.2.3.4.bc.example.com"] {
            assert_eq!(m.text(&sit(a)), a);
        }
        for a in ["192.168.1.20", "192.168.1.20/24", "::ffff:192.168.1.20", "2001:db8:1:2:aaaa::7", "fe80::1%12"] {
            assert_eq!(m.text(&sit(a)), VLASTNI_IP, "{a}");
        }
        assert_eq!(m.text(&m.mistni("10.9.9.9")), VLASTNI_IP);
        assert_eq!(m.text(&m.mistni("0.0.0.0")), "0.0.0.0");
        // Mimo síťové výpisy platí maska dál.
        assert_eq!(m.text("x --server 93.184.216.34"), "x --server 93.184.x.x");
        assert_eq!(m.text(&sit("IVA-router.lan")), "<uživatel>-router.lan");
    }

    #[test]
    fn otevrena_maska_nic_nemeni() {
        let m = Maska::otevrena();
        for s in [r"C:\Users\Jan Novak\Rozvod.docx", "x --password=Tajne123", "192.168.1.20", "a@b.cz"] {
            assert_eq!(m.text(s), s);
            assert_eq!(m.kratka_cesta(s), s);
            assert_eq!(m.text(&sit(s)), s);
        }
        assert_eq!(m.text(&verze("1.2.3.4")), "1.2.3.4");
        assert_eq!(m.text(&m.mistni("10.9.9.9")), "10.9.9.9");
    }

    #[test]
    fn domeny() {
        assert_eq!(domena("cache.google.com").as_deref(), Some("google.com"));
        assert_eq!(domena("a.b.co.uk.").as_deref(), Some("b.co.uk"));
        assert_eq!(domena("tiskarna").as_deref(), Some("(zařízení v místní síti)"));
        assert_eq!(domena("nas.local").as_deref(), Some("(zařízení v místní síti)"));
        assert_eq!(domena("10.1.2.3"), None);
        assert_eq!(domena(""), None);
    }

    #[test]
    fn projde_celou_odpoved_a_orez_az_po_masce() {
        let m = m();
        let v = m.hodnota(serde_json::json!({"a": ["IVA", {"cesta IVA": "Jan Novak"}], "n": 5}));
        assert_eq!(v, serde_json::json!({"a": ["<uživatel>", {"cesta <uživatel>": "<uživatel>"}], "n": 5}));
        let dlouhe = format!("{}Jan Novak", "x ".repeat(STROP_TEXTU / 2 - 2));
        let je = m.text(&dlouhe);
        assert!(!je.contains("Jan") && je.ends_with('…'), "{je}");
    }

    #[test]
    fn divne_vstupy_nepanikari() {
        let m = m();
        for s in ["", "::", ":", "\\\\", "C:\\Users\\", "İİİ\\Users\\İ", "ß:\\Users\\ẞ x", "….…:…", "1.2.3.", "a:", "\u{1}", "@.", "://:@"] {
            let _ = m.text(s);
            let _ = m.kratka_cesta(s);
        }
        // Dlouhý výpis pádu nesmí masku zdržet ani shodit.
        for kus in ["C:\\a ", "\\\\a ", "x~\\", "a.exe\n", "a.exe<", "-p x -u ", "a.exe b\\c ", "%OneDrive%\\", "\\home\\a ", "::1 ", "key= "] {
            let t = std::time::Instant::now();
            let _ = m.text(&dlouhy(&kus.repeat(14_000 / kus.len())));
            assert!(t.elapsed().as_secs() < 3, "{kus:?} {:?}", t.elapsed());
        }
        let _ = Maska::nova(&v(&["İİİİ", ""]), &v(&["ß ẞẞẞẞ"]), &[], &[]).text("C:\\Users\\İİİİx ßẞẞẞẞ iiii");
    }
}
