//! Texty od cizích zařízení: ořez a výběr z XML. Nic z toho se
//! nevykonává ani neukazuje jako HTML, jen se zobrazí.

/// Nejdelší údaj, který stojí za zobrazení.
const MAX: usize = 120;

/// Jeden řádek bez řídicích znaků a bez znaků měnících směr písma.
pub fn cisty(s: &str) -> String {
    let s: String = s
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control() && !matches!(*c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'))
        .take(MAX)
        .collect();
    s.trim().to_string()
}

pub fn neprazdny(s: &str) -> Option<String> {
    Some(cisty(s)).filter(|s| !s.is_empty())
}

fn entity(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// Najde `<znacka …>` (i s předponou jmenného prostoru) od `od` a vrátí
/// (začátek obsahu, konec obsahu, místo za koncovou značkou).
fn prvek(xml: &str, znacka: &str, od: usize) -> Option<(usize, usize, usize)> {
    let mut i = od;
    loop {
        let z = i + xml.get(i..)?.find('<')? + 1;
        let konec = z + xml.get(z..)?.find('>')?;
        i = konec + 1;
        let uvnitr = &xml[z..konec];
        let jmeno = uvnitr.split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("");
        if jmeno.is_empty() || jmeno.rsplit(':').next() != Some(znacka) {
            continue;
        }
        if uvnitr.ends_with('/') {
            return Some((i, i, i));
        }
        // I s koncem jména, ať </service nechytí </serviceType>.
        let zaver = format!("</{jmeno}>");
        let k = i + xml.get(i..)?.find(&zaver)?;
        return Some((i, k, k + zaver.len()));
    }
}

/// Text první značky toho jména; prázdný = None.
pub fn znacka(xml: &str, jmeno: &str) -> Option<String> {
    let (a, b, _) = prvek(xml, jmeno, 0)?;
    let s = xml.get(a..b)?;
    let s = s.trim().strip_prefix("<![CDATA[").and_then(|s| s.strip_suffix("]]>")).unwrap_or(s);
    neprazdny(&entity(s))
}

/// Obsahy všech značek toho jména, nejvýš `strop`.
pub fn bloky<'a>(xml: &'a str, jmeno: &str, strop: usize) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut i = 0;
    while out.len() < strop {
        let Some((a, b, dal)) = prvek(xml, jmeno, i) else { break };
        out.push(&xml[a..b]);
        i = dal;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_a_ciste_texty() {
        let x = "<?xml?><root xmlns=\"a\"><device><friendlyName> Ob&#39;ývák &amp; TV\n</friendlyName><s:x a='1'>5</s:x><empty/>\
                 <service><t>1</t></service><service><t>2</t></service></device></root>";
        assert_eq!(znacka(x, "friendlyName").as_deref(), Some("Ob'ývák & TV"));
        assert_eq!(znacka(x, "x").as_deref(), Some("5"));
        assert_eq!(znacka(x, "empty"), None);
        assert_eq!(znacka(x, "chybi"), None);
        let s = "<service><serviceType>a</serviceType><controlURL>/b</controlURL></service>";
        assert_eq!(znacka(bloky(s, "service", 9)[0], "controlURL").as_deref(), Some("/b"));
        let b = bloky(x, "service", 9);
        assert_eq!(b.iter().map(|b| znacka(b, "t").unwrap()).collect::<Vec<_>>(), ["1", "2"]);
        // Useknuté a rozbité XML nic nerozbije.
        for i in 0..x.len() {
            if let Some(kus) = x.get(..i) {
                znacka(kus, "friendlyName");
                bloky(kus, "service", 9);
            }
        }
        assert_eq!(cisty("a\u{202e}b\0c\td"), "abc d");
        assert_eq!(cisty(&"é".repeat(500)).chars().count(), MAX);
    }
}
