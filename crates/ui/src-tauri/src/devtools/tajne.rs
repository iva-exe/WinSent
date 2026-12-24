//! Vzory tajných hodnot v příkazech: hesla a tokeny ve volbách,
//! hlavičkách a adresách, známé tvary klíčů.
//!
//! Sdílí je maska můstku (src/mcp/maska.rs) a historie konzole. Příkaz
//! se vždycky spouští v původním znění, skrývá se jen to, co se ukládá.

use regex::{Captures, Regex};
use std::sync::LazyLock;

fn re(s: &str) -> Regex {
    Regex::new(s).expect("vzor tajné hodnoty")
}

macro_rules! vzor {
    ($jmeno:ident, $s:expr) => {
        pub static $jmeno: LazyLock<Regex> = LazyLock::new(|| re($s));
    };
}

// Celá jména voleb („pass“) a kusy slov („db_password“).
const TAJNE: &str = r"(?:[\w-]*(?:token|passw(?:or)?d|passphrase|pwd|heslo|secret|api[-_]?key|access[-_]?key|auth[-_]?key|license[-_]?key|credential|connectionstring)[\w-]*|(?:[\w-]*[-_])?(?:pass|pw|pin|psk|key))";
pub static TAJNE_ROVNA: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r#"(?i)((?:^|[^\p{{L}}\p{{N}}]){TAJNE}(?:\\?["']|&quot;)?\s*[=:]\s*)(\\"[^"]*"|"(?:\\.|[^"\\])*"|'[^']*'|&quot;.*?&quot;|[^\s"'&,}}]+)"#
    ))
});
pub static TAJNE_PREP: LazyLock<Regex> = LazyLock::new(|| {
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
pub static TAJNE_VOLBA: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r#"(?i)((?:^|[\s"'])(?:--?|/){TAJNE}[=:])("(?:\\.|[^"\\])*"|'[^']*'|[^\s"']+)"#
    ))
});
// `set "NAZEV=hodnota s mezerou"` — uvozovky jsou kolem celého přiřazení.
pub static TAJNE_SET: LazyLock<Regex> =
    LazyLock::new(|| re(&format!(r#"(?i)("{TAJNE}=)[^"\r\n]+"#)));
// Přiřazení v příkazu: hodnota sahá až k mezeře, i s čárkou.
static TAJNE_PRIRAZENI: LazyLock<Regex> =
    LazyLock::new(|| re(&format!(r#"(?i)((?:^|\s){TAJNE}=)[^\s"'&]+"#)));
vzor!(NET_USE, r"(?i)(\bnet1?(?:\.exe)?\W{1,3}(?:use|user)\s)[^\n]*");
vzor!(NOSIC, r"(?i)\b(bearer|basic)\s+[A-Za-z0-9+/._~=-]{8,}");
vzor!(
    KLICE,
    r"\b(?:gh[pousr]_[A-Za-z0-9]{16,}|github_pat_\w{16,}|glpat-[\w-]{16,}|(?:sk|rk|pk)_(?:live|test)_\w{8,}|sk-[\w-]{16,}|A[KS]IA[0-9A-Z]{12,}|AIza[\w-]{20,}|npm_[A-Za-z0-9]{20,}|hf_[A-Za-z0-9]{20,}|pypi-[\w-]{20,}|xox[abprs]-[\w-]{10,}|eyJ[\w-]{8,}\.[\w-]{8,}\.[\w-]*)"
);
vzor!(DLOUHY_KLIC, r"[A-Za-z0-9+/=_]{40,}");

// Jen pro příkazy z konzole: můstek adresy zkracuje celé.
// Heslo smí obsahovat i „@“, platí až ten poslední před lomítkem.
vzor!(UDAJE_V_URL, r#"(?i)(\b[a-z][a-z0-9+.-]*://)([^/\s"'?#]+)@"#);
// Tajná hodnota bez pomlček a rovnítka: podle příkazu, který ji čeká.
static HOLA: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r#"(?i)(\b(?:setx(?:\.exe)?\s+"?{TAJNE}"?|config\s+(?:--?\S+\s+|set\s+)*"?[^\s"=]*{TAJNE}"?|cargo\s+login|setapikey)\s+)("[^"]*"|'[^']*'|[^\s"'/-]\S*)"#
    ))
});

/// Příkaz z konzole pro uložení do historie: tajné hodnoty pryč, zbytek
/// beze změny (cesty, adresy ani jména se tu neskrývají).
pub fn skryj(prikaz: &str) -> String {
    let s = UDAJE_V_URL.replace_all(prikaz, |c: &Captures| {
        // „ssh://git@…“ není tajné, „https://token@…“ ano.
        if c[2].contains(':') || c[1].to_ascii_lowercase().starts_with("http") {
            format!("{}<skryto>@", &c[1])
        } else {
            c[0].to_string()
        }
    });
    let s = NET_USE.replace_all(&s, "${1}<skryto>");
    let s = KLICE.replace_all(&s, "<skryto>");
    let s = NOSIC.replace_all(&s, "$1 <skryto>");
    let s = TAJNE_SET.replace_all(&s, "${1}<skryto>");
    let s = TAJNE_PRIRAZENI.replace_all(&s, "${1}<skryto>");
    let s = TAJNE_VOLBA.replace_all(&s, "${1}<skryto>");
    let s = TAJNE_ROVNA.replace_all(&s, "${1}<skryto>");
    let s = TAJNE_PREP.replace_all(&s, "${1}<skryto>");
    let s = HOLA.replace_all(&s, "${1}<skryto>");
    let s = kratka_hesla(&s);
    // „-u“ je i u gitu a pipu; heslo je v něm, jen když má dvojtečku.
    let s = PRIHLASENI.replace_all(&s, |c: &Captures| {
        if c[2].contains(':') {
            format!("{}<skryto>", &c[1])
        } else {
            c[0].to_string()
        }
    });
    DLOUHY_KLIC
        .replace_all(&s, |c: &Captures| {
            // Víc lomítek má cesta, ne klíč.
            if c[0].matches('/').count() > 2 {
                c[0].to_string()
            } else {
                nahodny_klic(c)
            }
        })
        .into_owned()
}

pub fn kratka_hesla(s: &str) -> String {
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
pub fn nahodny_klic(c: &Captures) -> String {
    let t = &c[0];
    let ma = |f: fn(&u8) -> bool| t.bytes().filter(f).count() >= 3;
    if ma(u8::is_ascii_uppercase) && ma(u8::is_ascii_lowercase) && ma(u8::is_ascii_digit) {
        "<skryto>".into()
    } else {
        t.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn z_prikazu_zmizi_jen_tajne_hodnoty() {
        for (vstup, ma_byt) in [
            ("npm publish --token Tajne123 --tag beta", "npm publish --token <skryto> --tag beta"),
            ("x --password=\"Moje Tajne123\" -v", "x --password=<skryto> -v"),
            ("set API_KEY=Tajne123&& npm test", "set API_KEY=<skryto>&& npm test"),
            ("set \"DB_PASSWORD=Taj ne 123\"&& npm t", "set \"DB_PASSWORD=<skryto>\"&& npm t"),
            ("docker run -e MYSQL_ROOT_PASSWORD=Tajne,123 mysql", "docker run -e MYSQL_ROOT_PASSWORD=<skryto> mysql"),
            ("git clone https://jan:Taj@ne123@h.cz/a", "git clone https://<skryto>@h.cz/a"),
            ("setx DB_PASSWORD Tajne123 /m", "setx DB_PASSWORD <skryto> /m"),
            ("npm config set //reg.example.com/:_authToken Tajne123", "npm config set //reg.example.com/:_authToken <skryto>"),
            ("git config --global user.password Tajne123", "git config --global user.password <skryto>"),
            ("cargo login Tajne123", "cargo login <skryto>"),
            (
                "git clone https://jan:Tajne123@git.example.com/a/b.git D:\\Projekty\\b",
                "git clone https://<skryto>@git.example.com/a/b.git D:\\Projekty\\b",
            ),
            (
                "curl -H \"Authorization: Bearer Tajne123Tajne\" https://example.com/x",
                "curl -H \"Authorization: Bearer <skryto>\" https://example.com/x",
            ),
            ("curl -u jan:Tajne123 https://example.com", "curl -u <skryto> https://example.com"),
            ("docker login -u jan -p Tajne123 example.com", "docker login -u jan -p <skryto> example.com"),
            ("mysqldump -u root -pTajne123 db", "mysqldump -u root -p<skryto> db"),
        ] {
            let je = skryj(vstup);
            assert_eq!(je, ma_byt, "{vstup}");
            assert_eq!(skryj(&je), ma_byt, "podruhé: {vstup}");
        }
    }

    #[test]
    fn obycejne_prikazy_zustanou_cele() {
        for vstup in [
            "git push -u origin main",
            "git clone ssh://git@github.com/a/b.git",
            "git clone git@github.com:a/b.git",
            "git config --global user.name Jan",
            "pip install -U requests",
            "cargo test -p ui --lib -- --nocapture",
            "winget upgrade --id Git.Git -e --accept-source-agreements",
            "npm install -g typescript@5.4.0 --prefix C:\\Users\\Jan\\npm",
            "msiexec /x {1D8E6291-B0D5-35EC-8441-6616F567A0F7} /qn",
            "node D:/Projekty/Web2024/Src/Komponenty/Test123/Hlavni/index.js",
            "rd /s /q \"node_modules\"",
            "docker run -p 8080:80 nginx",
        ] {
            assert_eq!(skryj(vstup), vstup);
        }
    }
}
