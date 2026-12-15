//! Běhy konzole: plán kroků, jejich spuštění, výstup a konec.
//!
//! Běh je plán z jednoho nebo víc kroků pod jedním id — „aktualizovat
//! všechny instalace“ i „odinstalovat a pak uklidit PATH“ jsou pro
//! konzoli jeden běh s jedním Zastavit a jedním záznamem v historii.
//! Kroky jdou vždy po sobě: Windows Installer umí jen jednu instalaci
//! naráz a druhá by skončila kódem 1618.
//!
//! O úspěchu rozhoduje návratový kód (`vysledek`), ne to, jestli příkaz
//! psal na stderr.

use super::historie::{self, Dopadlo, Popis, Zapis};
use super::straz::{self, Hlidat};
use super::vysledek::{self, Rodina};
use super::*;
use std::sync::atomic::AtomicBool;

/// Cokoli, kam konzole posílá události (Tauri AppHandle; v testech kanál).
pub(super) type Odesilatel = Arc<dyn Fn(Udalost) + Send + Sync>;

#[derive(Debug, Clone)]
pub(super) enum Udalost {
    Radek(OutputEvent),
    Konec(ExitEvent),
}

/// Argumenty programu.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Argumenty {
    Seznam(Vec<String>),
    /// Zbytek příkazového řádku tak, jak ho zapsal výrobce
    /// (odinstalátor z registru): vlastní uvozovky by `Command` zkazil.
    Surove(String),
}

type Vnitrni = Box<dyn FnOnce(&mut Hlas, &AtomicBool) -> Result<(), String> + Send>;

pub(super) enum Akce {
    /// Sestavený příkaz (žádný shell).
    Program { exe: PathBuf, args: Argumenty },
    /// Řádek, který napsal uživatel — přes cmd.exe.
    Text(String),
    /// Práce WinSentu samotného (koš, úklid PATH, ověření).
    Vnitrni(Vnitrni),
}

pub(super) struct Krok {
    /// Čeho se týká („Git 2.34.1“) — do souhrnu víc kroků.
    pub nazev: String,
    /// Příkaz, jak ho vidí uživatel.
    pub prikaz: String,
    pub akce: Akce,
    pub cwd: Option<String>,
    pub rodina: Rodina,
    /// Spouští instalátor: čeká na Windows Installer.
    pub instalator: bool,
    pub hlidat: Option<Hlidat>,
    /// Konec až s celým stromem procesů: spouštěč aktualizace (git.exe,
    /// cmd) skončí dřív než instalátor, který pustil. Ručně napsaný řádek
    /// končí se skončením cmd (výstup se dočítá nejvýš 3 s) — démon nebo
    /// okno, které příkaz nechal běžet (`code .`, Gradle, MSBuild),
    /// konzoli nedrží a konec běhu ani WinSentu je nezabije.
    pub cely_strom: bool,
    /// Přeskočit, když předtím něco selhalo (úklid po odinstalaci).
    pub jen_po_uspechu: bool,
}

impl Krok {
    pub fn program(nazev: String, prikaz: String, argv: &[String], cwd: Option<String>) -> Krok {
        let exe = argv.first().map(PathBuf::from).unwrap_or_default();
        let winget = exe
            .file_stem()
            .is_some_and(|s| s.eq_ignore_ascii_case("winget"));
        Krok {
            nazev,
            prikaz,
            akce: Akce::Program {
                exe,
                args: Argumenty::Seznam(argv.get(1..).unwrap_or_default().to_vec()),
            },
            cwd,
            rodina: if winget { Rodina::Winget } else { Rodina::Jiny },
            instalator: false,
            hlidat: None,
            cely_strom: true,
            jen_po_uspechu: false,
        }
    }
    pub fn vnitrni(
        nazev: &str,
        jen_po_uspechu: bool,
        f: impl FnOnce(&mut Hlas, &AtomicBool) -> Result<(), String> + Send + 'static,
    ) -> Krok {
        Krok {
            nazev: nazev.into(),
            prikaz: String::new(),
            akce: Akce::Vnitrni(Box::new(f)),
            cwd: None,
            rodina: Rodina::Jiny,
            instalator: false,
            hlidat: None,
            cely_strom: true,
            jen_po_uspechu,
        }
    }
}

pub(super) struct Plan {
    pub kroky: Vec<Krok>,
    /// Vypsat před každým krokem jeho příkaz (víc kroků, odinstalace).
    /// U jediného příkazu ho konzole ukázala sama, když ho uživatel poslal.
    pub ohlasit: bool,
    pub popis: Popis,
    /// Čeho se běh dotkne (`souvisejici`); u ručně napsaného příkazu
    /// prázdné. Souběh se během, který sahá na tytéž nástroje, se odmítne.
    pub nastroje: HashSet<String>,
    /// Co se nespustí a proč — vypíše se na začátku.
    pub preskoceno: Vec<String>,
}

struct Beh {
    id: u32,
    zastavit: Arc<AtomicBool>,
    /// Běh spouští instalátor — takový smí být v celé aplikaci jen jeden.
    instalator: bool,
    /// Mimo zámek `BEHY`: zápis do roury, kterou nikdo nečte, se po zaplnění
    /// bufferu zasekne — a Zastavit i konec běhu musí projít i tehdy.
    stdin: Option<Arc<Mutex<ChildStdin>>>,
    job: Option<Arc<Job>>,
    pid: Option<u32>,
    nastroje: HashSet<String>,
}

/// Běžící příkazy. Každá konzole (nástroj, projekt) má nejvýš jeden —
/// to hlídá UI —, a všech dohromady nejvýš `MAX_BEHU`: víc souběžných
/// instalací by se praly o tytéž soubory a nikdo by je neuhlídal.
static BEHY: Mutex<Vec<Beh>> = Mutex::new(Vec::new());
static DALSI_BEH: AtomicU32 = AtomicU32::new(1);
pub(super) const MAX_BEHU: usize = 4;

fn behy() -> std::sync::MutexGuard<'static, Vec<Beh>> {
    BEHY.lock().unwrap_or_else(|e| e.into_inner())
}

/// Nejdelší příkaz, který konzole vezme z řádku. cmd.exe unese 8191
/// znaků; tolik nikdo ručně nenapíše a delší text bývá vlepený omyl.
pub(super) const MAX_DELKA_PRIKAZU: usize = 2000;

/// Ručně napsaný příkaz z konzole: jeden neprázdný řádek bez řídicích
/// znaků. Nový řádek by cmd.exe vzal jako konec příkazu a zbytek by
/// potichu zahodil; NUL by řádku utrhl uprostřed.
fn over_text_prikazu(text: &str) -> Result<&str, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("Prázdný příkaz".into());
    }
    if t.chars().count() > MAX_DELKA_PRIKAZU {
        return Err(format!("Příkaz je delší než {MAX_DELKA_PRIKAZU} znaků"));
    }
    if t.chars().any(|c| c.is_control()) {
        return Err("Příkaz smí být jen jeden řádek bez řídicích znaků".into());
    }
    Ok(t)
}

/// Pouští napsaný řádek instalátor? Takový nesmí běžet vedle jiné
/// instalace. Jen zjevné tvary — co spustí skript, poznat nejde.
pub(super) fn text_je_instalator(text: &str) -> bool {
    let m = text.to_lowercase().replace('"', " ");
    let slova: Vec<&str> = m.split_whitespace().collect();
    slova.iter().enumerate().any(|(i, s)| {
        let jm = s.rsplit('\\').next().unwrap_or(s);
        let jm = jm.strip_suffix(".exe").unwrap_or(jm);
        let dal = |v: &[&str]| slova.get(i + 1).is_some_and(|d| v.contains(d));
        match jm {
            "msiexec" => true,
            "winget" => dal(&["install", "upgrade", "update", "uninstall", "import", "configure"]),
            "choco" => dal(&["install", "upgrade", "uninstall"]),
            _ => false,
        }
    })
}

/// `cmd.exe /d /s /c "<text>"` — přesně jako řádek napsaný do terminálu.
/// `/d` vypne AutoRun z registru (cizí skript by běžel před každým
/// příkazem), `/s` řekne, že vnější uvozovky jsou jen obal a zbytek se
/// bere doslova. cmd.exe vždy z System32, nikdy z PATH ani z pracovní
/// složky. NoDefaultCurrentDirectoryInExePath: holé jméno (`cargo`,
/// `git`) cmd.exe hledá jen na PATH, ne nejdřív v pracovní složce — v
/// kořeni cizího repozitáře by jinak vyhrál jeho `cargo.bat`. Výslovné
/// `.\x` funguje dál.
fn prikaz_cmd(text: &str) -> Command {
    use std::os::windows::process::CommandExt;
    let mut c = Command::new(proc_env("SystemRoot").join(r"System32\cmd.exe"));
    c.raw_arg(format!("/d /s /c \"{text}\""));
    c.env("NoDefaultCurrentDirectoryInExePath", "1");
    c
}

// ─────────────────────────────── výstup ───────────────────────────────

/// Řádky běhu: do UI i do historie.
pub(super) struct Hlas {
    id: u32,
    posli: Odesilatel,
    zapis: Option<Zapis>,
    /// Kód, který winget vypsal za instalátor.
    uvnitr: Option<i32>,
}

impl Hlas {
    fn posli_radek(&mut self, stream: &'static str, line: String, chyba: bool, do_ui: bool) {
        if let Some(z) = self.zapis.as_mut() {
            z.radek(stream, &line, chyba);
        }
        if do_ui {
            (self.posli)(Udalost::Radek(OutputEvent {
                run_id: self.id,
                stream,
                line,
                chyba,
            }));
        }
    }
    fn vystup(&mut self, stream: &'static str, line: String) {
        let chyba = vysledek::je_chybovy_radek(stream, &line);
        if let Some(k) = vysledek::kod_instalatoru(&line) {
            self.uvnitr = Some(k);
        }
        self.posli_radek(stream, line, chyba, true);
    }
    /// Hlášení WinSentu (ne výstup procesu).
    pub fn sys(&mut self, text: impl Into<String>) {
        self.posli_radek("sys", text.into(), false, true);
    }
    pub fn chyba(&mut self, text: impl Into<String>) {
        self.posli_radek("sys", text.into(), true, true);
    }
    /// Hlas bez konzole, pro testy vnitřních kroků.
    #[cfg(test)]
    pub fn testovaci(posli: Odesilatel) -> Hlas {
        Hlas {
            id: 0,
            posli,
            zapis: None,
            uvnitr: None,
        }
    }
}

// ─────────────────────────────── spuštění ───────────────────────────────

/// Spustí plán. Vrací id běhu; výstup i konec chodí přes `posli`.
pub(super) fn spust_plan(plan: Plan, posli: Odesilatel) -> Result<u32, String> {
    if plan.kroky.is_empty() {
        return Err("Není co spustit".into());
    }
    let instalator = plan.kroky.iter().any(|k| k.instalator);
    let zastavit = Arc::new(AtomicBool::new(false));
    let id = {
        let mut bezi = behy();
        if bezi.len() >= MAX_BEHU {
            return Err(format!(
                "Běží už {MAX_BEHU} příkazy — počkej, až některý doběhne, nebo ho zastav."
            ));
        }
        // Dvě aktualizace téhož (rustup update + cargo install, winget --all +
        // winget --id) by se praly o tytéž soubory.
        if bezi.iter().any(|b| !b.nastroje.is_disjoint(&plan.nastroje)) {
            return Err(
                "Běží související příkaz (v konzoli jiného nástroje) — počkej, až doběhne, nebo ho zastav."
                    .into(),
            );
        }
        if instalator && bezi.iter().any(|b| b.instalator) {
            return Err(
                "V jiné konzoli právě běží instalátor. Windows umí jen jednu instalaci naráz — počkej, až doběhne."
                    .into(),
            );
        }
        let id = DALSI_BEH.fetch_add(1, AtomOrd::Relaxed);
        bezi.push(Beh {
            id,
            zastavit: zastavit.clone(),
            instalator,
            stdin: None,
            job: None,
            pid: None,
            nastroje: plan.nastroje.clone(),
        });
        id
    };
    let (start_tx, start_rx) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        // I kdyby krok zpanikařil, běh nesmí zůstat v seznamu navždy —
        // blokoval by další instalace.
        struct Uklid(u32);
        impl Drop for Uklid {
            fn drop(&mut self) {
                behy().retain(|b| b.id != self.0);
            }
        }
        let uklid = Uklid(id);
        let konec = proved(id, plan, posli.clone(), &zastavit, &start_tx);
        drop(uklid);
        posli(Udalost::Konec(konec));
    });
    // Chvíli počkat na proces: odpověď poslaná hned po startu už má kam jít.
    let _ = start_rx.recv_timeout(Duration::from_millis(500));
    Ok(id)
}

fn proved(
    id: u32,
    plan: Plan,
    posli: Odesilatel,
    zastavit: &AtomicBool,
    start: &mpsc::Sender<()>,
) -> ExitEvent {
    let zapis = historie::zacni(plan.popis);
    let historie_id = zapis.as_ref().map(|z| z.id);
    let mut hlas = Hlas {
        id,
        posli,
        zapis,
        uvnitr: None,
    };
    for p in &plan.preskoceno {
        hlas.sys(format!("Přeskočeno: {p}"));
    }
    // Příkazy (ne vnitřní úklid) se počítají do souhrnu.
    let prikazu = plan
        .kroky
        .iter()
        .filter(|k| !matches!(k.akce, Akce::Vnitrni(_)))
        .count();
    let mut v_poradku = 0;
    let mut selhalo: Vec<String> = Vec::new();
    let mut kod = None;
    let mut vyznam = None;
    for k in plan.kroky {
        if zastavit.load(AtomOrd::Relaxed) {
            break;
        }
        if k.jen_po_uspechu && !selhalo.is_empty() {
            continue;
        }
        let vnitrni = matches!(k.akce, Akce::Vnitrni(_));
        if !k.prikaz.is_empty() {
            hlas.posli_radek("cmd", k.prikaz.clone(), false, plan.ohlasit);
        }
        hlas.uvnitr = None;
        let nazev = k.nazev.clone();
        let rodina = k.rodina;
        match krok(&mut hlas, k, zastavit, start) {
            _ if zastavit.load(AtomOrd::Relaxed) => break,
            Ok(KonecKroku::Kod(c)) => {
                let v = vysledek::vyznam(c, rodina, hlas.uvnitr);
                if v.ok {
                    v_poradku += 1;
                    // Selhaný krok nesmí pozdější úspěch překrýt.
                    if selhalo.is_empty() {
                        kod = c;
                        vyznam = v.text.clone();
                    }
                } else {
                    kod = c;
                    vyznam = v.text.clone();
                    selhalo.push(nazev);
                }
                if prikazu > 1 {
                    let c = c.map(vysledek::zapis_kodu).unwrap_or_else(|| "?".into());
                    let t = v.text.map(|t| format!(" — {t}")).unwrap_or_default();
                    if v.ok {
                        hlas.sys(format!("V pořádku (kód {c}){t}"));
                    } else {
                        hlas.chyba(format!("Selhalo (kód {c}){t}"));
                    }
                }
            }
            Ok(KonecKroku::Hotovo) => {}
            Err(e) => {
                hlas.chyba(e.clone());
                vyznam = Some(e);
                selhalo.push(nazev);
                if !vnitrni {
                    kod = None;
                }
            }
        }
    }
    let zastaveno = zastavit.load(AtomOrd::Relaxed);
    let ok = !zastaveno && selhalo.is_empty();
    if zastaveno {
        (kod, vyznam) = (None, Some("zastaveno uživatelem".into()));
    } else if prikazu > 1 {
        let t = if ok {
            format!("všechno v pořádku ({v_poradku} z {prikazu})")
        } else {
            format!(
                "v pořádku {v_poradku} z {prikazu}; selhalo: {}",
                selhalo.join(", ")
            )
        };
        if ok {
            hlas.sys(format!("Hotovo: {t}"));
        } else {
            hlas.chyba(format!("Hotovo: {t}"));
        }
        vyznam = Some(t);
    } else if let Some(t) = vyznam.as_ref().filter(|_| kod.is_some_and(|k| k != 0)) {
        // Jeden příkaz: co jeho kód znamená, ať to není jen číslo.
        let t = format!("kód {}: {t}", vysledek::zapis_kodu(kod.unwrap_or(0)));
        hlas.posli_radek("sys", t, !ok, true);
    }
    if let Some(z) = hlas.zapis.take() {
        let vysledek = if zastaveno {
            "zastaveno"
        } else if ok {
            "ok"
        } else {
            "chyba"
        };
        historie::dokonci(
            z,
            Dopadlo {
                kod,
                vysledek,
                vyznam: vyznam.clone(),
            },
        );
    }
    ExitEvent {
        run_id: id,
        code: kod,
        ok,
        vyznam,
        historie: historie_id,
    }
}

enum KonecKroku {
    Kod(Option<i32>),
    /// Vnitřní krok — kód nemá.
    Hotovo,
}

/// Jak dlouho čekat, než doběhne cizí instalace.
const CEKANI_NA_MSI: Duration = Duration::from_secs(90);

/// Počká, až Windows Installer doběhne. Err = nedočkal se.
pub(super) fn pockej_na_msi(
    pracuje: &dyn Fn() -> bool,
    limit: Duration,
    krok: Duration,
    zastavit: &AtomicBool,
    hlas: &mut Hlas,
) -> Result<(), String> {
    if !pracuje() {
        return Ok(());
    }
    hlas.sys("Windows Installer právě něco instaluje — čekám, až doběhne…");
    let t = Instant::now();
    while t.elapsed() < limit {
        std::thread::sleep(krok);
        if zastavit.load(AtomOrd::Relaxed) || !pracuje() {
            return Ok(());
        }
    }
    Err("Windows Installer pořád instaluje něco jiného, takže se příkaz nespustil. Počkej, až instalace doběhne, a zkus to znovu.".into())
}

fn krok(
    hlas: &mut Hlas,
    k: Krok,
    zastavit: &AtomicBool,
    start: &mpsc::Sender<()>,
) -> Result<KonecKroku, String> {
    if let Some(h) = &k.hlidat {
        if let Some((blokuje, zprava)) = straz::zkontroluj(h, &straz::bezici()) {
            if blokuje {
                return Err(zprava);
            }
            hlas.sys(zprava);
        }
    }
    if k.instalator {
        pockej_na_msi(
            &straz::msi_pracuje,
            CEKANI_NA_MSI,
            Duration::from_secs(1),
            zastavit,
            hlas,
        )?;
        if zastavit.load(AtomOrd::Relaxed) {
            return Ok(KonecKroku::Hotovo);
        }
    }
    let (cmd, zvysit) = match k.akce {
        Akce::Vnitrni(f) => {
            f(hlas, zastavit)?;
            return Ok(KonecKroku::Hotovo);
        }
        Akce::Text(t) => (prikaz_cmd(&t), None),
        Akce::Program { exe, args } => {
            use std::os::windows::process::CommandExt;
            let mut c = Command::new(&exe);
            let text = match args {
                Argumenty::Seznam(v) => {
                    c.args(&v);
                    zobraz_prikaz(&v)
                }
                Argumenty::Surove(s) => {
                    c.raw_arg(&s);
                    s
                }
            };
            (c, Some((exe, text)))
        }
    };
    match proces(hlas, cmd, k.cwd.as_deref(), k.cely_strom, zastavit, start) {
        Ok(kod) => Ok(KonecKroku::Kod(kod)),
        // ERROR_ELEVATION_REQUIRED: program si v manifestu říká o práva
        // správce (odinstalátory). CreateProcess ho nespustí; přes shell
        // se Windows zeptají samy (UAC). WinSent práva nezvyšuje.
        Err(e) if e.raw_os_error() == Some(740) => match zvysit {
            Some((exe, args)) => {
                hlas.sys("Program potřebuje práva správce — Windows se zeptá (UAC). Jeho výstup se sem nepřenese.");
                okenni(hlas, &exe, &args, zastavit).map(KonecKroku::Kod)
            }
            None => Err(format!("Příkaz se nepodařilo spustit: {e}")),
        },
        Err(e) => Err(format!("Příkaz se nepodařilo spustit: {e}")),
    }
}

fn proces(
    hlas: &mut Hlas,
    mut cmd: Command,
    cwd: Option<&str>,
    cely_strom: bool,
    zastavit: &AtomicBool,
    start: &mpsc::Sender<()>,
) -> std::io::Result<Option<i32>> {
    use std::os::windows::process::CommandExt;
    let env = Prostredi::nacti();
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW);
    if let Some(d) = cwd.filter(|d| Path::new(d).is_dir()) {
        cmd.current_dir(d);
    }
    env.aplikuj(&mut cmd);
    for (k, v) in KONZOLE_ENV {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn()?;
    // Hned po spuštění — dřív, než stihne založit vlastní potomky.
    let job = Job::nova_konzole()
        .map(Arc::new)
        .filter(|j| j.pridej(&child));
    let stdin = child.stdin.take().map(|s| Arc::new(Mutex::new(s)));
    let pid = child.id();
    if let Some(b) = behy().iter_mut().find(|b| b.id == hlas.id) {
        b.stdin = stdin;
        b.job = job.clone();
        b.pid = Some(pid);
    }
    let _ = start.send(());
    // Zastavit mezi začátkem kroku a zápisem jobu by jinak nic nezabilo.
    if zastavit.load(AtomOrd::Relaxed) {
        ukonci(job.as_deref(), Some(pid));
    }

    enum Zprava {
        Data(usize, Vec<u8>),
        Konec,
    }
    let (tx, rx) = mpsc::channel::<Zprava>();
    let roury: [Option<Box<dyn Read + Send>>; 2] = [
        child.stdout.take().map(|s| Box::new(s) as _),
        child.stderr.take().map(|s| Box::new(s) as _),
    ];
    let mut zbyva = 0;
    for (i, r) in roury.into_iter().enumerate() {
        let Some(mut r) = r else { continue };
        zbyva += 1;
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut b = [0u8; 4096];
            loop {
                match r.read(&mut b) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if tx.send(Zprava::Data(i, b[..n].to_vec())).is_err() {
                            break;
                        }
                    }
                }
            }
            let _ = tx.send(Zprava::Konec);
        });
    }
    drop(tx);

    const PROUDY: [&str; 2] = ["out", "err"];
    let mut sk = [Skladac::novy(), Skladac::novy()];
    let mut kod: Option<Option<i32>> = None;
    let mut konec: Option<Instant> = None;
    loop {
        if zbyva > 0 {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(Zprava::Data(i, d)) => {
                    for l in sk[i].pridej(&d) {
                        hlas.vystup(PROUDY[i], l);
                    }
                }
                Ok(Zprava::Konec) => zbyva -= 1,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => zbyva = 0,
            }
            for (i, s) in sk.iter_mut().enumerate() {
                if let Some(l) = s.otazka() {
                    hlas.vystup(PROUDY[i], l);
                }
            }
        } else if konec.is_none() {
            std::thread::sleep(Duration::from_millis(100));
        }
        if kod.is_none() {
            kod = match child.try_wait() {
                Ok(Some(s)) => Some(s.code()),
                Ok(None) => None,
                Err(_) => Some(None),
            };
        }
        // Aktualizace končí, až skončí celý strom: spouštěč (git.exe, cmd)
        // může skončit dřív než instalátor, který pustil. Do té doby konzole
        // ukazuje „běží“ a Zastavit funguje; jinak by job s KILL_ON_JOB_CLOSE
        // zabil dobíhající instalátor hned po uvolnění. Ručně napsaný řádek
        // končí s cmd; co v jobu zbylo, se po dočtení pustí.
        if konec.is_none() && kod.is_some() {
            let strom = cely_strom
                && job
                    .as_ref()
                    .and_then(|j| j.aktivnich())
                    .is_some_and(|n| n > 0);
            if !strom {
                konec = Some(Instant::now());
            }
        }
        // Dočtení výstupu nejvýš 3 s: vnuk (démon), který zdědil rouru,
        // by ji jinak držel otevřenou — na EOF spoléhat nejde.
        if konec.is_some_and(|k| zbyva == 0 || k.elapsed() > Duration::from_secs(3)) {
            break;
        }
    }
    for (i, s) in sk.iter_mut().enumerate() {
        if let Some(l) = s.zbytek() {
            hlas.vystup(PROUDY[i], l);
        }
    }
    if let Some(j) = job.as_ref().filter(|_| !cely_strom) {
        if j.aktivnich().is_some_and(|n| n > 0) {
            j.pust();
        }
    }
    if let Some(b) = behy().iter_mut().find(|b| b.id == hlas.id) {
        (b.stdin, b.job, b.pid) = (None, None, None);
    }
    Ok(kod.flatten())
}

/// Program s oknem a právy správce přes ShellExecuteEx: respektuje jeho
/// manifest, takže se Windows zeptají (UAC). Čeká na něj i na jeho kopie
/// — Inno a NSIS se zkopírují do %TEMP% a původní proces hned skončí.
fn okenni(
    hlas: &mut Hlas,
    exe: &Path,
    args: &str,
    zastavit: &AtomicBool,
) -> Result<Option<i32>, String> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, GetProcessId, TerminateProcess, WaitForSingleObject,
    };
    use windows::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    win_sys::wic::init_com_for_thread();
    let wexe = HSTRING::from(exe.as_os_str());
    let wargs = HSTRING::from(args);
    let wdir = HSTRING::from(exe.parent().unwrap_or(Path::new("")).as_os_str());
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpFile: PCWSTR(wexe.as_ptr()),
        lpParameters: PCWSTR(wargs.as_ptr()),
        lpDirectory: PCWSTR(wdir.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: struktura podle kontraktu API, řetězce žijí po celé volání.
    if let Err(e) = unsafe { ShellExecuteExW(&mut info) } {
        // 0x800704C7 = ERROR_CANCELLED: UAC odmítnuté.
        return if e.code().0 as u32 == 0x8007_04C7 {
            Err("Dotaz na práva správce (UAC) byl odmítnutý — nic se nezměnilo.".into())
        } else {
            Err(format!("Program se nepodařilo spustit: {e}"))
        };
    }
    let h = info.hProcess;
    if h.is_invalid() {
        return Err("Windows nevrátily, co spustily — výsledek nejde sledovat.".into());
    }
    // SAFETY: platný handle z ShellExecuteExW; zavře se jednou na konci.
    let pid = unsafe { GetProcessId(h) };
    // Stejné sledování jako u odinstalace v Programs: potomek se pozná
    // podle rodiče a času vzniku, cizí (prohlížeč s dotazníkem „proč
    // odcházíte“) konec nedrží.
    let koren = (pid, crate::uninstall::cas_vzniku(h).unwrap_or(0));
    let temp = crate::uninstall::dlouha_mala(&std::env::temp_dir());
    let slozka = exe
        .parent()
        .map(crate::uninstall::dlouha_mala)
        .unwrap_or_default();
    let (mut strom, mut cizi) = (HashSet::new(), HashSet::new());
    let mut kod = None;
    let mut buf = Vec::new();
    loop {
        std::thread::sleep(Duration::from_millis(400));
        let radky: Vec<(u32, u32, i64)> = win_sys::proc::snapshot_processes(&mut buf)
            .map(|p| {
                p.iter()
                    .map(|r| (r.pid, r.parent_pid, r.create_time))
                    .collect()
            })
            .unwrap_or_default();
        crate::uninstall::rozsir_potomky(koren, &radky, &mut strom, &mut cizi, |pid| {
            crate::uninstall::patri_k_odinstalaci(pid, &temp, &slozka)
        });
        let zije = radky.iter().any(|&(p, _, c)| strom.contains(&(p, c)));
        // SAFETY: platný handle; výstup je lokální proměnná.
        unsafe {
            if kod.is_none() && WaitForSingleObject(h, 0) == WAIT_OBJECT_0 {
                let mut k = 0u32;
                kod = Some(GetExitCodeProcess(h, &mut k).ok().map(|_| k as i32));
            }
            if zastavit.load(AtomOrd::Relaxed) {
                if kod.is_none() && TerminateProcess(h, 1).is_err() {
                    hlas.sys("Program běží s právy správce, takže ho WinSent ukončit nemůže — zavři jeho okno ručně.");
                }
                break;
            }
        }
        if kod.is_some() && !zije {
            break;
        }
    }
    // SAFETY: handle z ShellExecuteExW, zavírá se jednou.
    unsafe {
        let _ = CloseHandle(h);
    }
    Ok(kod.flatten())
}

fn ukonci(job: Option<&Job>, pid: Option<u32>) {
    match (job, pid) {
        (Some(j), _) => j.ukonci(),
        // Job se nepodařilo přiřadit (proces v cizím jobu bez nesting):
        // aspoň přímý potomek.
        (None, Some(p)) => {
            let _ = win_sys::procinfo::terminate(p);
        }
        (None, None) => {}
    }
}

/// Spustí řádek, který uživatel napsal do konzole, přes cmd.exe — pod
/// jeho účtem, bez zvyšování práv, jako v jeho vlastním terminálu.
/// `cwd` určuje hostitel (profil, nebo kořen projektu z cache), nikdy UI.
pub(super) fn spust_text(
    text: &str,
    cwd: &Path,
    mut popis: Popis,
    posli: Odesilatel,
) -> Result<u32, String> {
    let t = over_text_prikazu(text)?.to_string();
    let instalator = text_je_instalator(&t);
    popis.prikazy = vec![t.clone()];
    let krok = Krok {
        nazev: t.clone(),
        prikaz: t.clone(),
        instalator,
        akce: Akce::Text(t),
        cwd: Some(cwd.to_string_lossy().to_string()),
        // „msiexec /i …“ napsaný ručně vrací stejné kódy (3010 = restart).
        rodina: if instalator {
            Rodina::Instalator
        } else {
            Rodina::Jiny
        },
        hlidat: None,
        cely_strom: false,
        jen_po_uspechu: false,
    };
    spust_plan(
        Plan {
            kroky: vec![krok],
            ohlasit: false,
            popis,
            nastroje: HashSet::new(),
            preskoceno: Vec::new(),
        },
        posli,
    )
}

pub(super) fn posli_stdin(run_id: u32, text: &str) -> Result<(), String> {
    let stdin = {
        let behy = behy();
        let b = behy
            .iter()
            .find(|b| b.id == run_id)
            .ok_or("Příkaz už neběží")?;
        b.stdin.clone().ok_or("Příkaz teď nepřijímá vstup")?
    };
    // Předchozí odpověď ještě visí v plné rouře (příkaz stdin nečte):
    // druhé vlákno by viselo taky. Zastavit rouru uvolní.
    let mut stdin = stdin
        .try_lock()
        .map_err(|_| "Příkaz zatím nepřečetl předchozí vstup")?;
    // Jeden řádek odpovědi; delší text do odpovědi na otázku nepatří.
    let t: String = text
        .chars()
        .filter(|c| *c != '\r' && *c != '\n')
        .take(1000)
        .collect();
    stdin
        .write_all(format!("{t}\r\n").as_bytes())
        .and_then(|_| stdin.flush())
        .map_err(|e| format!("Vstup se nepodařilo poslat: {e}"))
}

pub(super) fn zastav(run_id: u32) -> Result<(), String> {
    let behy = behy();
    let b = behy
        .iter()
        .find(|b| b.id == run_id)
        .ok_or("Příkaz už neběží")?;
    b.zastavit.store(true, AtomOrd::Relaxed);
    ukonci(b.job.as_deref(), b.pid);
    Ok(())
}
