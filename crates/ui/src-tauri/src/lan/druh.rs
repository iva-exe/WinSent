//! Co je to za zařízení. Odhad z toho, co o sobě hlásí; když nic
//! neřekne, zůstane „nezname“ — podle výrobce se hádá jen tam, kde nic
//! jiného nevyrábí.

pub struct Stopy<'a> {
    pub brana: bool,
    pub ja: bool,
    /// Služby mDNS („_ipp._tcp“).
    pub sluzby: Vec<&'a str>,
    /// Typ zařízení z UPnP.
    pub upnp: &'a str,
    /// Jména, model a výrobce malými písmeny za sebou.
    pub text: String,
    pub netbios: bool,
    pub vyrobce: &'a str,
}

/// Slova v textu → druh. Pořadí rozhoduje.
const SLOVA: &[(&[&str], &str)] = &[
    (&["iphone", "android-", "galaxy-s", "galaxy-a", "pixel-", "redmi", "oneplus", "poco-"], "telefon"),
    (&["ipad", "galaxy-tab", "tablet"], "tablet"),
    (&["playstation", "ps4-", "ps5-", "xbox", "nintendo"], "konzole"),
    (&["printer", "tiskarna", "tiskárna", "laserjet", "officejet", "deskjet", "epson", "brother", "canon mg", "canon ts", "pixma", "kyocera"], "tiskarna"),
    (&["synology", "diskstation", "qnap", "truenas", "wdmycloud", "readynas"], "nas"),
    (&["camera", "ipcam", "hikvision", "dahua", "reolink", "kamera"], "kamera"),
    (&["homepod", "audioaccessory", "sonos", "echo-", "soundbar", "google home", "nest mini", "nest audio", "speaker", "denon", "yamaha", "reproduktor", "clock"], "repro"),
    (&["chromecast", "appletv", "apple tv", "bravia", "shield", "fire tv", "webos", "tizen", "android tv", "google tv", "smart-tv", "[tv]", "roku", "mitv", "mibox", "televize"], "tv"),
    (&["access point", "accesspoint", "repeater", "extender", "unifi ap", "deco", "mesh"], "ap"),
    (&["macbook", "laptop", "notebook", "thinkpad"], "notebook"),
    (&["desktop-", "imac", "macmini", "macpro", "raspberrypi", "raspberry"], "pocitac"),
];

const VYROBCI: &[(&[&str], &str)] = &[
    (&["espressif", "tuya", "shelly", "allterco", "signify", "philips lighting", "sonoff", "ikea", "nuki", "netatmo", "tado", "altobeam", "bsh haus", "miele", "irobot", "roborock", "ecobee", "ecovacs", "dreame", "dyson", "withings", "danfoss", "electrolux", "whirlpool", "daikin", "gree electric", "midea group"], "domacnost"),
    (&["hikvision", "dahua", "reolink", "axis communications"], "kamera"),
    (&["sonos"], "repro"),
    (&["nintendo", "sony interactive"], "konzole"),
    (&["synology", "qnap"], "nas"),
    (&["roku", "tp vision", "vizio"], "tv"),
    (&["brother industries", "seiko epson", "kyocera display", "lexmark"], "tiskarna"),
];

fn najdi(text: &str, seznam: &[(&[&str], &'static str)]) -> Option<&'static str> {
    seznam.iter().find(|(s, _)| s.iter().any(|s| text.contains(s))).map(|(_, d)| *d)
}

pub fn odhad(s: &Stopy) -> &'static str {
    if s.ja {
        return "pocitac";
    }
    if s.brana {
        return "router";
    }
    let ma = |t: &str| s.sluzby.contains(&t);
    match s.upnp {
        "InternetGatewayDevice" => return "router",
        "WLANAccessPointDevice" => return "ap",
        "Printer" => return "tiskarna",
        _ => {}
    }
    if ma("_ipp._tcp") || ma("_ipps._tcp") || ma("_printer._tcp") || ma("_pdl-datastream._tcp") {
        return "tiskarna";
    }
    if let Some(d) = najdi(&s.text, SLOVA) {
        return d;
    }
    if ma("_androidtvremote2._tcp") || ma("_amzn-wplay._tcp") {
        return "tv";
    }
    if ma("_sonos._tcp") {
        return "repro";
    }
    if ma("_axis-video._tcp") {
        return "kamera";
    }
    if ma("_adisk._tcp") {
        return "nas";
    }
    if ma("_apple-mobdev2._tcp") {
        return "telefon";
    }
    if s.upnp == "MediaRenderer" || ma("_googlecast._tcp") {
        return "tv";
    }
    if ma("_raop._tcp") || ma("_spotify-connect._tcp") {
        return "repro";
    }
    if ["_hap._tcp", "_hue._tcp", "_shelly._tcp", "_esphomelib._tcp", "_miio._udp", "_matter._tcp", "_home-assistant._tcp", "_homeconnect._tcp"]
        .iter()
        .any(|t| ma(t))
    {
        return "domacnost";
    }
    if let Some(d) = najdi(&s.vyrobce.to_lowercase(), VYROBCI) {
        return d;
    }
    if s.netbios || ma("_workstation._tcp") || ma("_smb._tcp") {
        return "pocitac";
    }
    // Vymyšlenou adresu mívají telefony a tablety, ale i notebooky —
    // tolik jistoty, aby se to tvrdilo, v tom není.
    "nezname"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(text: &str, sluzby: &[&'static str], vyrobce: &'static str) -> &'static str {
        odhad(&Stopy {
            brana: false,
            ja: false,
            sluzby: sluzby.to_vec(),
            upnp: "",
            text: text.to_lowercase(),
            netbios: false,
            vyrobce,
        })
    }

    #[test]
    fn druhy() {
        assert_eq!(s("Petrův iPhone", &[], "Apple"), "telefon");
        assert_eq!(s("Obývák Chromecast", &["_googlecast._tcp"], "Google"), "tv");
        assert_eq!(s("Kuchyň Google Home Mini", &["_googlecast._tcp"], "Google"), "repro");
        assert_eq!(s("HP", &["_ipp._tcp", "_http._tcp"], "Hewlett Packard"), "tiskarna");
        assert_eq!(s("", &[], "Espressif"), "domacnost");
        assert_eq!(s("", &[], "Apple"), "nezname");
        assert_eq!(s("DESKTOP-ABC", &[], "Intel Corporate"), "pocitac");
    }
}
