// Co znamená port protějšku — lidsky. Port říká, jakou službu program
// použil, ne co přenášel; víc o obsahu Winsent neví a vědět nechce.
const PORTY = {
	20: 'FTP — soubory',
	21: 'FTP — soubory',
	22: 'SSH',
	25: 'odesílání pošty',
	53: 'DNS — hledání adres',
	80: 'web (HTTP)',
	110: 'pošta (POP3)',
	123: 'přesný čas (NTP)',
	143: 'pošta (IMAP)',
	443: 'web (HTTPS)',
	445: 'sdílené složky',
	465: 'odesílání pošty',
	587: 'odesílání pošty',
	853: 'DNS — hledání adres',
	993: 'pošta (IMAP)',
	995: 'pošta (POP3)',
	1883: 'MQTT',
	1900: 'hledání zařízení v síti',
	3306: 'databáze MySQL',
	3389: 'vzdálená plocha',
	3478: 'hovory a hry (STUN)',
	5222: 'zprávy (XMPP)',
	5228: 'oznámení Google',
	5353: 'hledání zařízení v síti',
	5432: 'databáze PostgreSQL',
	6379: 'databáze Redis',
	8080: 'web (HTTP)',
	8443: 'web (HTTPS)',
	9418: 'Git'
};

export function sluzbaPortu(port) {
	if (!port) return '—';
	if (port >= 27015 && port <= 27050) return 'Steam';
	return PORTY[port] ?? `port ${port}`;
}

// Porty domácích zařízení. Zvlášť, protože na serverech v internetu
// znamenají něco jiného.
const DOMA = {
	21: 'soubory (FTP)',
	22: 'vzdálená správa (SSH)',
	23: 'vzdálená správa (Telnet)',
	53: 'DNS',
	139: 'sdílené složky (starší)',
	515: 'tisk (LPD)',
	548: 'sdílené složky Apple',
	554: 'video z kamery (RTSP)',
	631: 'tisk (IPP)',
	5000: 'web (HTTP)',
	5001: 'web (HTTPS)',
	5357: 'zařízení Windows (WSD)',
	5900: 'vzdálená plocha (VNC)',
	7000: 'AirPlay',
	8008: 'Chromecast',
	8009: 'Chromecast',
	8123: 'Home Assistant',
	9100: 'tisk (přímý)',
	32400: 'Plex',
	62078: 'iPhone nebo iPad'
};

/// Služba na zařízení v místní síti.
export const sluzbaZarizeni = (port) => DOMA[port] ?? sluzbaPortu(port);
/// Služby, které posílají data nešifrovaně, a co to znamená.
export const NESIFROVANE = new Map([
	[21, 'heslo i soubory jdou sítí nešifrovaně'],
	[23, 'heslo i příkazy jdou sítí nešifrovaně'],
	[554, 'obraz jde sítí nešifrovaně'],
	[1883, 'zprávy a obvykle i heslo jdou sítí nešifrovaně'],
	[5900, 'vzdálená plocha, obvykle nešifrovaná']
]);
