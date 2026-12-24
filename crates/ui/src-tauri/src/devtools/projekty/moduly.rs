//! Dev tools → Projekty → Moduly a zdraví projektu; Knihovny → Ve projektech.
//!
//! Moduly: závislosti, které projekt sám deklaruje (package.json,
//! Cargo.toml, requirements.txt / pyproject.toml, pom.xml, build.gradle),
//! a verze, které jsou opravdu nainstalované (node_modules, Cargo.lock,
//! virtuální prostředí, lokální repozitář Mavenu/Gradlu). Jen čtení
//! souborů — žádné `npm ls`, žádný `cargo metadata`. Složky projektu se
//! procházejí omezeně (hloubka, počet složek a manifestů), bez odkazů
//! a bez těžkých složek (node_modules, target…), a jen při otevření
//! projektu; výsledek se drží v cache do obnovení.
//!
//! Zdraví (zranitelnosti, zastaralé balíčky, velikost složek se
//! závislostmi) se spouští jen na kliknutí. Audit a `outdated` jdou na
//! síť; spouští se přes `spust` (bez okna, s limitem, v Job objectu)
//! s pevným argv a cestami z vlastního prohledání — z UI přichází jen id
//! projektu. Úklid WinSent sám nikdy nedělá: jen předvyplní příkaz do
//! konzole projektu, kde ho uživatel spustí Enterem.

use super::*;

// ─────────────────────────────── DTO ───────────────────────────────

/// Odpověď `query_dev_project_modules`.
#[derive(Debug, Clone, Serialize)]
pub struct ModulyDto {
    pub id: String,
    pub manifests: Vec<Manifest>,
    /// Procházení narazilo na strop (složky, manifesty) — něco může chybět.
    pub truncated: bool,
    pub loaded_ts: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Manifest {
    /// npm | cargo | python | maven | gradle
    pub kind: &'static str,
    /// Cesta relativně ke kořeni projektu (lomítka `/`).
    pub path: String,
    pub name: Option<String>,
    /// Správce podle zámku: npm | pnpm | yarn | bun | cargo | poetry | uv | pipenv | pdm | pip.
    pub manager: Option<String>,
    /// Zámek relativně ke kořeni projektu.
    pub lockfile: Option<String>,
    pub deps: Vec<Modul>,
    pub notes: Vec<String>,
    /// Složka manifestu (pro audit / outdated).
    #[serde(skip)]
    dir: PathBuf,
    /// Složka se zámkem.
    #[serde(skip)]
    lock_dir: Option<PathBuf>,
    /// Python: virtuální prostředí projektu.
    #[serde(skip)]
    venv: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Modul {
    pub name: String,
    /// prod | dev | build | optional | workspace
    pub section: &'static str,
    /// Deklarovaný požadavek („^5“, „1.0“, „>=2,<3“).
    pub wanted: Option<String>,
    pub installed: Option<String>,
    /// ok | missing | mismatch | unknown | local
    pub status: &'static str,
    pub note: Option<String>,
}

// ───────────────────────────── TOML (podmnožina) ─────────────────────────────
//
// Jen tolik, kolik potřebují Cargo.toml, Cargo.lock a pyproject.toml:
// tabulky, pole tabulek, tečkované klíče, řetězce všech čtyř druhů,
// pole i přes víc řádků a inline tabulky. Data a čísla zůstávají textem.

#[derive(Debug, Clone, PartialEq)]
enum Tv {
    S(String),
    B(bool),
    N(String),
    A(Vec<Tv>),
    T(Vec<(String, Tv)>),
}

impl Tv {
    fn s(&self) -> Option<&str> {
        match self {
            Tv::S(s) => Some(s),
            _ => None,
        }
    }
    fn b(&self) -> Option<bool> {
        match self {
            Tv::B(b) => Some(*b),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
struct TomlZaznam {
    /// Pořadí hlavičky tabulky (rozliší jednotlivé `[[package]]`).
    blok: usize,
    tab: Vec<String>,
    klic: Vec<String>,
    v: Tv,
}

/// Logické řádky: bez komentářů, víceřádková pole a řetězce v jednom.
fn toml_radky(text: &str) -> Vec<String> {
    let c: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut hloubka: i32 = 0;
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        match ch {
            '"' | '\'' => {
                let tri = i + 2 < c.len() && c[i + 1] == ch && c[i + 2] == ch;
                let start = i;
                if tri {
                    i += 3;
                    while i < c.len()
                        && !(i + 2 < c.len() && c[i] == ch && c[i + 1] == ch && c[i + 2] == ch)
                    {
                        if ch == '"' && c[i] == '\\' {
                            i += 1;
                        }
                        i += 1;
                    }
                    i = (i + 3).min(c.len());
                } else {
                    i += 1;
                    while i < c.len() && c[i] != ch && c[i] != '\n' {
                        if ch == '"' && c[i] == '\\' {
                            i += 1;
                        }
                        i += 1;
                    }
                    i = (i + 1).min(c.len());
                }
                cur.extend(&c[start..i]);
                continue;
            }
            '#' => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            '[' | '{' => {
                hloubka += 1;
                cur.push(ch);
            }
            ']' | '}' => {
                hloubka = (hloubka - 1).max(0);
                cur.push(ch);
            }
            '\n' => {
                if hloubka > 0 {
                    cur.push(' ');
                } else {
                    let t = cur.trim();
                    if !t.is_empty() {
                        out.push(t.to_string());
                    }
                    cur.clear();
                }
            }
            '\r' => {}
            _ => cur.push(ch),
        }
        i += 1;
    }
    let t = cur.trim();
    if !t.is_empty() {
        out.push(t.to_string());
    }
    out
}

struct Ctec {
    c: Vec<char>,
    i: usize,
}

impl Ctec {
    fn novy(s: &str) -> Self {
        Ctec {
            c: s.chars().collect(),
            i: 0,
        }
    }
    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }
    fn ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.i += 1;
        }
    }
    fn zacina(&self, s: &str) -> bool {
        s.chars()
            .enumerate()
            .all(|(k, ch)| self.c.get(self.i + k) == Some(&ch))
    }
    fn retezec(&mut self) -> Option<String> {
        let q = self.peek()?;
        let tri = if q == '"' { "\"\"\"" } else { "'''" };
        let mut out = String::new();
        if self.zacina(tri) {
            self.i += 3;
            // Nový řádek hned po otevření se nepočítá (TOML).
            if self.peek() == Some('\n') {
                self.i += 1;
            }
            while self.i < self.c.len() && !self.zacina(tri) {
                if q == '"' && self.peek() == Some('\\') {
                    self.i += 1;
                    out.extend(self.escape());
                    continue;
                }
                out.push(self.c[self.i]);
                self.i += 1;
            }
            self.i += 3;
            return Some(out);
        }
        self.i += 1;
        loop {
            let ch = self.peek()?;
            self.i += 1;
            if ch == q {
                return Some(out);
            }
            if q == '"' && ch == '\\' {
                out.extend(self.escape());
                continue;
            }
            out.push(ch);
        }
    }
    /// Za zpětným lomítkem (to už je přečtené).
    fn escape(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.i += 1;
        Some(match ch {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            'b' => '\u{8}',
            'f' => '\u{c}',
            'u' | 'U' => {
                let n = if ch == 'u' { 4 } else { 8 };
                let h: String = self.c.iter().skip(self.i).take(n).collect();
                self.i += n;
                char::from_u32(u32::from_str_radix(&h, 16).ok()?)?
            }
            c => c,
        })
    }
    /// Tečkovaný klíč až po `=`, `]` nebo konec.
    fn klic(&mut self) -> Option<Vec<String>> {
        let mut casti = Vec::new();
        loop {
            self.ws();
            match self.peek() {
                Some('"') | Some('\'') => casti.push(self.retezec()?),
                Some(c) if c.is_ascii_alphanumeric() || c == '_' || c == '-' => {
                    let mut s = String::new();
                    while let Some(c) = self.peek() {
                        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                            s.push(c);
                            self.i += 1;
                        } else {
                            break;
                        }
                    }
                    casti.push(s);
                }
                _ => return None,
            }
            self.ws();
            if self.peek() == Some('.') {
                self.i += 1;
                continue;
            }
            return Some(casti);
        }
    }
    fn hodnota(&mut self) -> Option<Tv> {
        self.ws();
        match self.peek()? {
            '"' | '\'' => self.retezec().map(Tv::S),
            '[' => {
                self.i += 1;
                let mut v = Vec::new();
                loop {
                    self.ws();
                    match self.peek()? {
                        ']' => {
                            self.i += 1;
                            break;
                        }
                        ',' => self.i += 1,
                        _ => v.push(self.hodnota()?),
                    }
                }
                Some(Tv::A(v))
            }
            '{' => {
                self.i += 1;
                let mut v = Vec::new();
                loop {
                    self.ws();
                    match self.peek()? {
                        '}' => {
                            self.i += 1;
                            break;
                        }
                        ',' => self.i += 1,
                        _ => {
                            let k = self.klic()?;
                            self.ws();
                            if self.peek()? != '=' {
                                return None;
                            }
                            self.i += 1;
                            let h = self.hodnota()?;
                            v.push((k.join("."), h));
                        }
                    }
                }
                Some(Tv::T(v))
            }
            _ => {
                let mut s = String::new();
                while let Some(c) = self.peek() {
                    if matches!(c, ',' | ']' | '}') || c.is_whitespace() {
                        break;
                    }
                    s.push(c);
                    self.i += 1;
                }
                if s.is_empty() {
                    return None;
                }
                Some(match s.as_str() {
                    "true" => Tv::B(true),
                    "false" => Tv::B(false),
                    _ => Tv::N(s),
                })
            }
        }
    }
}

fn parse_toml(text: &str) -> Vec<TomlZaznam> {
    let mut out = Vec::new();
    let mut tab: Vec<String> = Vec::new();
    let mut blok = 0;
    for r in toml_radky(text) {
        if r.starts_with('[') {
            let vnitrek = if r.starts_with("[[") {
                r.strip_prefix("[[").and_then(|x| x.strip_suffix("]]"))
            } else {
                r.strip_prefix('[').and_then(|x| x.strip_suffix(']'))
            };
            if let Some(k) = vnitrek.and_then(|v| Ctec::novy(v).klic()) {
                tab = k;
                blok += 1;
            }
            continue;
        }
        let mut p = Ctec::novy(&r);
        let Some(klic) = p.klic() else { continue };
        p.ws();
        if p.peek() != Some('=') {
            continue;
        }
        p.i += 1;
        let Some(v) = p.hodnota() else { continue };
        out.push(TomlZaznam {
            blok,
            tab: tab.clone(),
            klic,
            v,
        });
    }
    out
}

// ───────────────────────────── Cargo ─────────────────────────────

#[derive(Debug, Default, Clone, PartialEq)]
struct CargoDep {
    version: Option<String>,
    workspace: bool,
    path: Option<String>,
    git: Option<String>,
    package: Option<String>,
    optional: bool,
}

impl CargoDep {
    fn nastav(&mut self, pole: &str, v: &Tv) {
        match pole {
            "version" => self.version = v.s().map(str::to_string),
            "workspace" => self.workspace = v.b().unwrap_or(false),
            "path" => self.path = v.s().map(str::to_string),
            "git" => self.git = v.s().map(str::to_string),
            "package" => self.package = v.s().map(str::to_string),
            "optional" => self.optional = v.b().unwrap_or(false),
            _ => {}
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
struct CargoToml {
    name: Option<String>,
    workspace: bool,
    /// (sekce, jméno, závislost) v pořadí deklarace.
    deps: Vec<(&'static str, String, CargoDep)>,
}

fn cargo_sekce(s: &str) -> Option<&'static str> {
    Some(match s {
        "dependencies" => "prod",
        "dev-dependencies" | "dev_dependencies" => "dev",
        "build-dependencies" | "build_dependencies" => "build",
        _ => return None,
    })
}

fn parse_cargo_toml(text: &str) -> CargoToml {
    let mut out = CargoToml::default();
    for z in parse_toml(text) {
        if z.tab.first().is_some_and(|t| t == "workspace") {
            out.workspace = true;
        }
        let cela: Vec<&str> = z
            .tab
            .iter()
            .chain(z.klic.iter())
            .map(String::as_str)
            .collect();
        if cela == ["package", "name"] {
            out.name = z.v.s().map(str::to_string);
            continue;
        }
        let (sekce, idx) = match cela.as_slice() {
            [s, ..] if cargo_sekce(s).is_some() => (cargo_sekce(s), 1),
            ["target", _, s, ..] if cargo_sekce(s).is_some() => (cargo_sekce(s), 3),
            ["workspace", "dependencies", ..] => (Some("workspace"), 2),
            _ => (None, 0),
        };
        let Some(sekce) = sekce else { continue };
        let Some(jmeno) = cela.get(idx) else { continue };
        let zbytek = &cela[idx + 1..];
        let pos = match out
            .deps
            .iter()
            .position(|(s, n, _)| *s == sekce && n == jmeno)
        {
            Some(p) => p,
            None => {
                out.deps
                    .push((sekce, jmeno.to_string(), CargoDep::default()));
                out.deps.len() - 1
            }
        };
        let d = &mut out.deps[pos].2;
        match (zbytek, &z.v) {
            ([], Tv::S(v)) => d.version = Some(v.clone()),
            ([], Tv::T(pole)) => {
                for (k, v) in pole {
                    d.nastav(k, v);
                }
            }
            ([pole], v) => d.nastav(pole, v),
            _ => {}
        }
    }
    out
}

/// Cargo.lock: jméno → [(verze, místní = bez `source`)].
type Zamek = HashMap<String, Vec<(String, bool)>>;

fn parse_cargo_lock(text: &str) -> Zamek {
    let mut bloky: Vec<(usize, Option<String>, Option<String>, bool)> = Vec::new();
    for z in parse_toml(text) {
        if z.tab != ["package"] || z.klic.len() != 1 {
            continue;
        }
        if bloky.last().is_none_or(|b| b.0 != z.blok) {
            bloky.push((z.blok, None, None, true));
        }
        let Some(b) = bloky.last_mut() else { continue };
        match z.klic[0].as_str() {
            "name" => b.1 = z.v.s().map(str::to_string),
            "version" => b.2 = z.v.s().map(str::to_string),
            "source" => b.3 = false,
            _ => {}
        }
    }
    let mut out: HashMap<String, Vec<(String, bool)>> = HashMap::new();
    for (_, n, v, mistni) in bloky {
        if let (Some(n), Some(v)) = (n, v) {
            out.entry(n).or_default().push((v, mistni));
        }
    }
    out
}

/// Požadavek Cargo → zápis, kterému rozumí `splnuje_semver` („1.0“ = „^1.0“).
fn cargo_pozadavek(req: &str) -> String {
    req.split(',')
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(|k| {
            if k.starts_with(|c: char| c.is_ascii_digit()) {
                format!("^{k}")
            } else {
                k.replace(' ', "")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn vyber_z_locku(verze: &[(String, bool)], req: Option<&str>, mistni: bool) -> Option<String> {
    if verze.len() == 1 {
        return Some(verze[0].0.clone());
    }
    if mistni {
        if let Some(v) = verze.iter().find(|v| v.1) {
            return Some(v.0.clone());
        }
    }
    let r = req.map(cargo_pozadavek);
    verze
        .iter()
        .filter(|(v, _)| {
            r.as_deref()
                .is_none_or(|r| splnuje_semver(v, r) != Some(false))
        })
        .map(|(v, _)| v.clone())
        .max_by(|a, b| porovnej(a, b))
}

// ───────────────────────────── npm ─────────────────────────────

/// Jméno balíčku jako cesta pod node_modules („@scope/jmeno“) — jen
/// když nejde ven (package.json je cizí obsah).
fn npm_cesta(jmeno: &str) -> Option<PathBuf> {
    let casti: Vec<&str> = jmeno.split('/').collect();
    let ok = !casti.is_empty()
        && casti.len() <= 2
        && casti.iter().all(|c| {
            !c.is_empty()
                && *c != "."
                && *c != ".."
                && !c.contains(['\\', ':', '*', '?', '"', '<', '>', '|'])
        })
        && (casti.len() == 1 || casti[0].starts_with('@'));
    ok.then(|| casti.iter().collect())
}

/// Složky od `od` nahoru po kořen projektu (včetně).
fn nahoru(od: &Path, root: &Path) -> Vec<PathBuf> {
    let r = norm(root);
    let mut out = Vec::new();
    let mut d = Some(od);
    while let Some(x) = d {
        let n = norm(x);
        if !pod(&n, &r) {
            break;
        }
        out.push(x.to_path_buf());
        if n == r {
            break;
        }
        d = x.parent();
    }
    out
}

fn nm_verze(slozky: &[PathBuf], jmeno: &str) -> Option<String> {
    let rel = npm_cesta(jmeno)?;
    slozky.iter().find_map(|d| {
        let t =
            std::fs::read_to_string(d.join("node_modules").join(&rel).join("package.json")).ok()?;
        json_pole(&t, &["version"])
    })
}

const NPM_ZAMKY: &[(&str, &str)] = &[
    ("bun.lock", "bun"),
    ("bun.lockb", "bun"),
    ("pnpm-lock.yaml", "pnpm"),
    ("yarn.lock", "yarn"),
    ("package-lock.json", "npm"),
    ("npm-shrinkwrap.json", "npm"),
];

/// Deklarace z package.json: (jméno, packageManager, [(sekce, jméno, požadavek)]).
type NpmDeklarace = (
    Option<String>,
    Option<String>,
    Vec<(&'static str, String, String)>,
);

fn parse_package_json(text: &str) -> Option<NpmDeklarace> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    let o = v.as_object()?;
    let s = |k: &str| o.get(k).and_then(|x| x.as_str()).map(str::to_string);
    let mut deps = Vec::new();
    for (k, sekce) in [
        ("dependencies", "prod"),
        ("devDependencies", "dev"),
        ("optionalDependencies", "optional"),
    ] {
        if let Some(m) = o.get(k).and_then(|x| x.as_object()) {
            for (n, r) in m {
                deps.push((sekce, n.clone(), r.as_str().unwrap_or("").to_string()));
            }
        }
    }
    let pm = s("packageManager").map(|p| p.split('@').next().unwrap_or(&p).to_string());
    Some((s("name"), pm.filter(|p| !p.is_empty()), deps))
}

fn npm_manifest(soubor: &Path, root: &Path) -> Option<Manifest> {
    let dir = soubor.parent()?.to_path_buf();
    let text = std::fs::read_to_string(soubor).ok()?;
    let (name, pm, deklarace) = parse_package_json(&text)?;
    if deklarace.is_empty() {
        return None;
    }
    let slozky = nahoru(&dir, root);
    let mut notes = Vec::new();
    let mut lock: Option<(PathBuf, &str)> = None;
    'hledej: for d in &slozky {
        for (z, m) in NPM_ZAMKY {
            if d.join(z).is_file() {
                lock = Some((d.join(z), m));
                break 'hledej;
            }
        }
    }
    let nm = slozky.iter().any(|d| d.join("node_modules").is_dir());
    if !nm {
        notes.push("Složka node_modules chybí — závislosti nejsou nainstalované.".into());
    }
    let deps = deklarace
        .into_iter()
        .map(|(sekce, n, req)| {
            let installed = nm_verze(&slozky, &n);
            let mistni = ["workspace:", "file:", "link:", "portal:"]
                .iter()
                .any(|p| req.starts_with(p));
            let url = req.contains("://") || req.starts_with("git") || req.starts_with("github:");
            let (status, note) = if mistni {
                (
                    if installed.is_some() {
                        "local"
                    } else {
                        "missing"
                    },
                    Some("místní balíček".to_string()),
                )
            } else if url {
                (
                    if installed.is_some() { "ok" } else { "missing" },
                    Some("z gitu / URL".to_string()),
                )
            } else {
                match &installed {
                    None => ("missing", None),
                    Some(v) => {
                        let rozsah = match req.strip_prefix("npm:") {
                            Some(a) => a.rsplit_once('@').map(|(_, r)| r).unwrap_or(""),
                            None => req.as_str(),
                        };
                        let sedi = (!v.contains('-') && !rozsah.is_empty())
                            .then(|| splnuje_semver(v, rozsah))
                            .flatten();
                        if sedi == Some(false) {
                            (
                                "mismatch",
                                Some(format!("nainstalovaná verze nesplňuje {req}")),
                            )
                        } else {
                            ("ok", None)
                        }
                    }
                }
            };
            Modul {
                name: n,
                section: sekce,
                wanted: Some(req).filter(|r| !r.is_empty()),
                installed,
                status,
                note,
            }
        })
        .collect();
    Some(Manifest {
        kind: "npm",
        path: String::new(),
        name,
        manager: pm.or_else(|| lock.as_ref().map(|(_, m)| m.to_string())),
        lockfile: lock.as_ref().map(|(p, _)| relativni(p, root)),
        deps,
        notes,
        dir,
        lock_dir: lock.and_then(|(p, _)| p.parent().map(Path::to_path_buf)),
        venv: None,
    })
}

// ───────────────────────────── Python ─────────────────────────────

/// PEP 503: názvy nerozlišují velikost ani `-`/`_`/`.`.
fn pep503(n: &str) -> String {
    let mut out = String::new();
    let mut pomlcka = false;
    for c in n.chars() {
        if matches!(c, '-' | '_' | '.') {
            if !pomlcka {
                out.push('-');
            }
            pomlcka = true;
        } else {
            out.extend(c.to_lowercase());
            pomlcka = false;
        }
    }
    out
}

/// PEP 508 („requests[socks]>=2.31; python_version>'3.8'“) → (jméno, požadavek).
fn pep508(radek: &str) -> Option<(String, Option<String>)> {
    let r = radek.split(';').next().unwrap_or("").trim();
    let konec = r
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
        .unwrap_or(r.len());
    let jmeno = &r[..konec];
    if jmeno.is_empty() || !jmeno.starts_with(|c: char| c.is_ascii_alphanumeric()) {
        return None;
    }
    let mut zbytek = r[konec..].trim_start();
    if zbytek.starts_with('[') {
        zbytek = zbytek
            .find(']')
            .map(|i| &zbytek[i + 1..])
            .unwrap_or("")
            .trim_start();
    }
    let spec = zbytek
        .trim_start_matches('(')
        .trim_end_matches(')')
        .trim()
        .replace(' ', "");
    Some((jmeno.to_string(), Some(spec).filter(|s| !s.is_empty())))
}

fn parse_requirements(text: &str) -> Vec<(String, Option<String>)> {
    text.lines()
        .map(|l| l.split(" #").next().unwrap_or("").trim())
        .filter(|l| {
            !l.is_empty() && !l.starts_with('#') && !l.starts_with('-') && !l.contains("://")
        })
        .filter_map(pep508)
        .collect()
}

/// pyproject.toml: (jméno, [(sekce, jméno, požadavek, poznámka)]).
type PyDeklarace = (
    Option<String>,
    Vec<(&'static str, String, Option<String>, Option<String>)>,
);

fn parse_pyproject(text: &str) -> PyDeklarace {
    let mut name = None;
    let mut deps = Vec::new();
    type Py = Vec<(&'static str, String, Option<String>, Option<String>)>;
    let z_pole = |sekce: &'static str, v: &Tv, skupina: Option<&str>, deps: &mut Py| {
        if let Tv::A(a) = v {
            for x in a {
                if let Some((n, s)) = x.s().and_then(pep508) {
                    deps.push((sekce, n, s, skupina.map(|g| format!("skupina {g}"))));
                }
            }
        }
    };
    for z in parse_toml(text) {
        let cela: Vec<&str> = z
            .tab
            .iter()
            .chain(z.klic.iter())
            .map(String::as_str)
            .collect();
        match cela.as_slice() {
            ["project", "name"] | ["tool", "poetry", "name"] => {
                name = name.or_else(|| z.v.s().map(str::to_string))
            }
            ["project", "dependencies"] => z_pole("prod", &z.v, None, &mut deps),
            ["project", "optional-dependencies", g] => z_pole("optional", &z.v, Some(g), &mut deps),
            ["dependency-groups", g] => z_pole("dev", &z.v, Some(g), &mut deps),
            ["tool", "poetry", sekce @ ("dependencies" | "dev-dependencies"), n]
            | ["tool", "poetry", "group", _, sekce @ "dependencies", n]
                if !n.eq_ignore_ascii_case("python") =>
            {
                let sekce = if *sekce == "dependencies" && cela[2] != "group" {
                    "prod"
                } else {
                    "dev"
                };
                let req = match &z.v {
                    Tv::S(s) => Some(s.clone()),
                    Tv::T(t) => t
                        .iter()
                        .find(|(k, _)| k == "version")
                        .and_then(|(_, v)| v.s().map(str::to_string)),
                    _ => None,
                };
                deps.push((sekce, n.to_string(), req.filter(|r| r != "*"), None));
            }
            _ => {}
        }
    }
    (name, deps)
}

/// Virtuální prostředí projektu (složka s pyvenv.cfg) od `dir` nahoru.
fn najdi_venv(slozky: &[PathBuf]) -> Option<PathBuf> {
    slozky.iter().find_map(|d| {
        [".venv", "venv", "env"]
            .iter()
            .map(|n| d.join(n))
            .find(|v| v.join("pyvenv.cfg").is_file())
    })
}

/// Nainstalované balíčky venv: jméno (PEP 503) → verze z `*.dist-info`.
fn venv_balicky(venv: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for e in std::fs::read_dir(venv.join(r"Lib\site-packages"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let n = e.file_name().to_string_lossy().to_string();
        let Some(z) = n
            .strip_suffix(".dist-info")
            .or_else(|| n.strip_suffix(".egg-info"))
        else {
            continue;
        };
        if let Some((jm, v)) = z.split_once('-') {
            out.insert(pep503(jm), v.to_string());
        }
    }
    out
}

fn py_manifest(soubor: &Path, root: &Path) -> Option<Manifest> {
    let dir = soubor.parent()?.to_path_buf();
    let text = std::fs::read_to_string(soubor).ok()?;
    let jmeno_souboru = soubor
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let (name, deklarace) = if jmeno_souboru == "pyproject.toml" {
        parse_pyproject(&text)
    } else {
        let sekce = if jmeno_souboru.contains("dev") || jmeno_souboru.contains("test") {
            "dev"
        } else {
            "prod"
        };
        (
            None,
            parse_requirements(&text)
                .into_iter()
                .map(|(n, s)| (sekce, n, s, None))
                .collect(),
        )
    };
    if deklarace.is_empty() {
        return None;
    }
    let slozky = nahoru(&dir, root);
    let venv = najdi_venv(&slozky);
    let mut notes = Vec::new();
    let nainst = match &venv {
        Some(v) => Some(venv_balicky(v)),
        None => {
            notes.push(
                "Virtuální prostředí (.venv, venv) v projektu není — nainstalované verze nejde zjistit."
                    .into(),
            );
            None
        }
    };
    let manager = slozky.iter().find_map(|d| {
        [
            ("poetry.lock", "poetry"),
            ("uv.lock", "uv"),
            ("Pipfile.lock", "pipenv"),
            ("pdm.lock", "pdm"),
        ]
        .iter()
        .find(|(z, _)| d.join(z).is_file())
        .map(|(z, m)| (d.join(z), *m))
    });
    let deps = deklarace
        .into_iter()
        .map(|(sekce, n, req, note)| {
            let installed = nainst.as_ref().and_then(|m| m.get(&pep503(&n)).cloned());
            let status = match (&nainst, &installed) {
                (None, _) => "unknown",
                (Some(_), None) => "missing",
                (Some(_), Some(v)) => {
                    let sedi = req
                        .as_deref()
                        .filter(|r| r.starts_with(['=', '<', '>', '!', '~']))
                        .and_then(|r| splnuje_pep440(v, r));
                    if sedi == Some(false) {
                        "mismatch"
                    } else {
                        "ok"
                    }
                }
            };
            Modul {
                name: n,
                section: sekce,
                wanted: req,
                installed,
                status,
                note,
            }
        })
        .collect();
    Some(Manifest {
        kind: "python",
        path: String::new(),
        name,
        manager: Some(
            manager
                .as_ref()
                .map(|(_, m)| m.to_string())
                .unwrap_or_else(|| "pip".into()),
        ),
        lockfile: manager.as_ref().map(|(p, _)| relativni(p, root)),
        deps,
        notes,
        dir,
        lock_dir: None,
        venv,
    })
}

// ───────────────────────────── Java ─────────────────────────────

fn bez_komentaru_xml(t: &str) -> String {
    let mut out = String::new();
    let mut z = t;
    while let Some(a) = z.find("<!--") {
        out.push_str(&z[..a]);
        z = match z[a..].find("-->") {
            Some(b) => &z[a + b + 3..],
            None => "",
        };
    }
    out.push_str(z);
    out
}

fn xml_bez_bloku(t: &str, tag: &str) -> String {
    let (o, c) = (format!("<{tag}>"), format!("</{tag}>"));
    let mut out = String::new();
    let mut z = t;
    while let Some(a) = z.find(&o) {
        out.push_str(&z[..a]);
        z = match z[a..].find(&c) {
            Some(b) => &z[a + b + c.len()..],
            None => "",
        };
    }
    out.push_str(z);
    out
}

fn xml_hodnota(t: &str, tag: &str) -> Option<String> {
    let (o, c) = (format!("<{tag}>"), format!("</{tag}>"));
    let a = t.find(&o)? + o.len();
    let b = t[a..].find(&c)? + a;
    Some(t[a..b].trim().to_string()).filter(|s| !s.is_empty())
}

/// pom.xml → (artefakt projektu, [(sekce, "g:a", verze)]).
type JavaDeklarace = (Option<String>, Vec<(&'static str, String, Option<String>)>);

fn parse_pom(text: &str) -> JavaDeklarace {
    let t = bez_komentaru_xml(text);
    let mut props: HashMap<String, String> = HashMap::new();
    if let Some(p) = xml_hodnota(&t, "properties") {
        let mut z = p.as_str();
        while let Some(a) = z.find('<') {
            let po = &z[a + 1..];
            let Some(b) = po.find('>') else { break };
            let tag = &po[..b];
            if tag.starts_with('/') || tag.ends_with('/') {
                z = &po[b + 1..];
                continue;
            }
            let c = format!("</{tag}>");
            match po[b + 1..].find(&c) {
                Some(e) => {
                    props.insert(tag.to_string(), po[b + 1..b + 1 + e].trim().to_string());
                    z = &po[b + 1 + e + c.len()..];
                }
                None => z = &po[b + 1..],
            }
        }
    }
    let mut hlava = t.clone();
    for tag in [
        "parent",
        "dependencies",
        "dependencyManagement",
        "build",
        "profiles",
        "properties",
    ] {
        hlava = xml_bez_bloku(&hlava, tag);
    }
    if let Some(v) = xml_hodnota(&hlava, "version") {
        props.insert("project.version".into(), v);
    }
    let rozbal = |s: String| -> String {
        match s.strip_prefix("${").and_then(|x| x.strip_suffix('}')) {
            Some(k) => props.get(k).cloned().unwrap_or(s),
            None => s,
        }
    };
    let mut telo = t.clone();
    for tag in ["dependencyManagement", "build", "profiles"] {
        telo = xml_bez_bloku(&telo, tag);
    }
    let mut deps = Vec::new();
    let mut z = telo.as_str();
    while let Some(a) = z.find("<dependency>") {
        let po = &z[a + 12..];
        let Some(b) = po.find("</dependency>") else {
            break;
        };
        let d = &po[..b];
        z = &po[b..];
        let (Some(g), Some(ar)) = (xml_hodnota(d, "groupId"), xml_hodnota(d, "artifactId")) else {
            continue;
        };
        let sekce = match xml_hodnota(d, "scope").as_deref() {
            Some("test") => "dev",
            Some("provided") | Some("system") => "build",
            _ => "prod",
        };
        deps.push((
            sekce,
            format!("{}:{}", rozbal(g), rozbal(ar)),
            xml_hodnota(d, "version").map(rozbal),
        ));
    }
    (xml_hodnota(&hlava, "artifactId"), deps)
}

const GRADLE_KONF: &[&str] = &[
    "implementation",
    "api",
    "compileOnly",
    "runtimeOnly",
    "testImplementation",
    "testRuntimeOnly",
    "testCompileOnly",
    "androidTestImplementation",
    "annotationProcessor",
    "kapt",
    "ksp",
    "developmentOnly",
];

fn parse_gradle(text: &str) -> Vec<(&'static str, String, Option<String>)> {
    let mut out = Vec::new();
    for r in text.lines() {
        let r = r.trim();
        let Some(k) = GRADLE_KONF.iter().find(|k| {
            r.strip_prefix(**k)
                .is_some_and(|z| z.starts_with(['(', ' ', '"', '\'']))
        }) else {
            continue;
        };
        let z = r[k.len()..]
            .trim_start()
            .trim_start_matches('(')
            .trim_start();
        let Some(q) = z.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
            continue;
        };
        let Some(konec) = z[1..].find(q) else {
            continue;
        };
        let souradnice = &z[1..1 + konec];
        let casti: Vec<&str> = souradnice
            .split('@')
            .next()
            .unwrap_or("")
            .split(':')
            .collect();
        if casti.len() < 2 || casti[0].is_empty() || casti[1].is_empty() {
            continue;
        }
        let sekce = if k.starts_with("test") || k.starts_with("androidTest") {
            "dev"
        } else if matches!(*k, "compileOnly" | "annotationProcessor" | "kapt" | "ksp") {
            "build"
        } else {
            "prod"
        };
        out.push((
            sekce,
            format!("{}:{}", casti[0], casti[1]),
            casti
                .get(2)
                .map(|v| v.to_string())
                .filter(|v| !v.is_empty()),
        ));
    }
    out
}

fn bezpecny_clanek(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && !s.contains(['\\', '/', ':', '$', '{', '}'])
}

/// Je artefakt v lokálním úložišti (stažený)? None = nejde říct.
fn java_stazeno(koren: &Path, gradle: bool, jmeno: &str, verze: &str) -> Option<bool> {
    let (g, a) = jmeno.split_once(':')?;
    if !bezpecny_clanek(a) || !bezpecny_clanek(verze) {
        return None;
    }
    let mut p = koren.to_path_buf();
    if gradle {
        if !bezpecny_clanek(g) {
            return None;
        }
        p.push(g);
    } else {
        for c in g.split('.') {
            if !bezpecny_clanek(c) {
                return None;
            }
            p.push(c);
        }
    }
    Some(p.join(a).join(verze).is_dir())
}

fn java_manifest(soubor: &Path, gradle: bool) -> Option<Manifest> {
    let dir = soubor.parent()?.to_path_buf();
    let text = std::fs::read_to_string(soubor).ok()?;
    let (name, deklarace) = if gradle {
        (None, parse_gradle(&text))
    } else {
        parse_pom(&text)
    };
    if deklarace.is_empty() {
        return None;
    }
    let env = Prostredi::nacti();
    let koren = if gradle {
        env.prom("GRADLE_USER_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| env.profil.join(".gradle"))
            .join(r"caches\modules-2\files-2.1")
    } else {
        env.profil.join(r".m2\repository")
    };
    let deps = deklarace
        .into_iter()
        .map(|(sekce, n, v)| {
            let stazeno = v
                .as_deref()
                .and_then(|v| java_stazeno(&koren, gradle, &n, v));
            let (status, installed, note) = match (&v, stazeno) {
                (None, _) => (
                    "unknown",
                    None,
                    Some("verze z rodiče / BOM / katalogu".to_string()),
                ),
                (Some(_), None) => ("unknown", None, None),
                (Some(v), Some(true)) => ("ok", Some(v.clone()), None),
                (Some(_), Some(false)) => {
                    ("missing", None, Some("v lokálním úložišti není".into()))
                }
            };
            Modul {
                name: n,
                section: sekce,
                wanted: v,
                installed,
                status,
                note,
            }
        })
        .collect();
    Some(Manifest {
        kind: if gradle { "gradle" } else { "maven" },
        path: String::new(),
        name,
        manager: Some(if gradle { "gradle" } else { "maven" }.into()),
        lockfile: None,
        deps,
        notes: Vec::new(),
        dir,
        lock_dir: None,
        venv: None,
    })
}

// ───────────────────────────── Cargo manifest ─────────────────────────────

/// Paměť jednoho průchodu projektem: zámky a kořeny workspace se čtou jednou.
#[derive(Default)]
struct PametCargo {
    zamky: HashMap<PathBuf, Option<Zamek>>,
    workspace: HashMap<PathBuf, Option<CargoToml>>,
}

fn cargo_manifest(soubor: &Path, root: &Path, pamet: &mut PametCargo) -> Option<Manifest> {
    let dir = soubor.parent()?.to_path_buf();
    let text = std::fs::read_to_string(soubor).ok()?;
    let ct = parse_cargo_toml(&text);
    if ct.name.is_none() && !ct.workspace {
        return None;
    }
    let slozky = nahoru(&dir, root);
    let lock_soubor = slozky
        .iter()
        .map(|d| d.join("Cargo.lock"))
        .find(|p| p.is_file());
    let lock = lock_soubor.as_ref().and_then(|p| {
        pamet
            .zamky
            .entry(p.clone())
            .or_insert_with(|| {
                std::fs::read_to_string(p)
                    .ok()
                    .map(|t| parse_cargo_lock(&t))
            })
            .clone()
    });
    // Kořen workspace: nejbližší Cargo.toml s [workspace] (i tenhle sám).
    let ws: Option<CargoToml> = if ct.workspace {
        Some(ct.clone())
    } else {
        slozky.iter().skip(1).find_map(|d| {
            let p = d.join("Cargo.toml");
            pamet
                .workspace
                .entry(p.clone())
                .or_insert_with(|| {
                    std::fs::read_to_string(&p)
                        .ok()
                        .map(|t| parse_cargo_toml(&t))
                        .filter(|c| c.workspace)
                })
                .clone()
        })
    };
    let mut notes = Vec::new();
    if lock.is_none() {
        notes.push("Cargo.lock nenalezen — použité verze ukáže až první sestavení.".into());
    }
    let deps = ct
        .deps
        .iter()
        .map(|(sekce, n, d)| {
            let mut d = d.clone();
            let mut note = None;
            if d.workspace {
                match ws
                    .as_ref()
                    .and_then(|w| w.deps.iter().find(|(s, x, _)| *s == "workspace" && x == n))
                {
                    Some((_, _, w)) => {
                        let optional = d.optional;
                        d = CargoDep {
                            optional,
                            ..w.clone()
                        };
                        note = Some("z workspace".to_string());
                    }
                    None => note = Some("z workspace (kořen nenalezen)".to_string()),
                }
            }
            let balik = d.package.clone().unwrap_or_else(|| n.clone());
            if d.package.is_some() {
                note = Some(format!("balík {balik}"));
            }
            let installed = lock.as_ref().and_then(|l| {
                l.get(&balik)
                    .and_then(|v| vyber_z_locku(v, d.version.as_deref(), d.path.is_some()))
            });
            let status = match (&lock, &installed) {
                (None, _) => "unknown",
                _ if d.path.is_some() => {
                    note = Some(format!("místní: {}", d.path.clone().unwrap_or_default()));
                    "local"
                }
                (Some(_), None) if d.optional || *sekce == "workspace" => "unknown",
                (Some(_), None) => "missing",
                (Some(_), Some(v)) => {
                    if d.git.is_some() {
                        note = Some("z gitu".into());
                    }
                    let sedi = d
                        .version
                        .as_deref()
                        .and_then(|r| splnuje_semver(v, &cargo_pozadavek(r)));
                    if sedi == Some(false) {
                        "mismatch"
                    } else {
                        "ok"
                    }
                }
            };
            if d.optional && note.is_none() {
                note = Some("volitelná (feature)".into());
            }
            Modul {
                name: n.clone(),
                section: sekce,
                wanted: d.version.clone(),
                installed,
                status,
                note,
            }
        })
        .collect();
    Some(Manifest {
        kind: "cargo",
        path: String::new(),
        name: ct.name.clone(),
        manager: Some("cargo".into()),
        lockfile: lock_soubor.as_ref().map(|p| relativni(p, root)),
        deps,
        notes,
        dir,
        lock_dir: lock_soubor.and_then(|p| p.parent().map(Path::to_path_buf)),
        venv: None,
    })
}

// ───────────────────────────── procházení ─────────────────────────────

const MAX_HLOUBKA: usize = 4;
const MAX_SLOZEK: usize = 3000;
const MAX_MANIFESTU: usize = 60;

/// Těžká složka se závislostmi / sestavením (pro velikost a úklid).
#[derive(Debug, Clone)]
struct Tezka {
    cesta: PathBuf,
    /// node_modules | target | venv
    druh: &'static str,
}

#[derive(Debug, Default)]
struct Pruchod {
    manifesty: Vec<PathBuf>,
    tezke: Vec<Tezka>,
    useknuto: bool,
}

fn je_manifest(n: &str) -> bool {
    matches!(
        n,
        "package.json"
            | "cargo.toml"
            | "pyproject.toml"
            | "pom.xml"
            | "build.gradle"
            | "build.gradle.kts"
    ) || (n.ends_with(".txt") && n.contains("requirements"))
}

fn projdi(root: &Path) -> Pruchod {
    let mut p = Pruchod::default();
    let mut fronta = std::collections::VecDeque::from([(root.to_path_buf(), 0usize)]);
    let mut slozek = 0;
    while let Some((d, hl)) = fronta.pop_front() {
        slozek += 1;
        if slozek > MAX_SLOZEK {
            p.useknuto = true;
            break;
        }
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        let mut soubory: Vec<PathBuf> = Vec::new();
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            let n = e.file_name().to_string_lossy().to_lowercase();
            if ft.is_dir() {
                let druh = match n.as_str() {
                    "node_modules" => Some("node_modules"),
                    "target" if d.join("Cargo.toml").is_file() => Some("target"),
                    ".venv" | "venv" | "env" if e.path().join("pyvenv.cfg").is_file() => {
                        Some("venv")
                    }
                    _ => None,
                };
                if let Some(druh) = druh {
                    p.tezke.push(Tezka {
                        cesta: e.path(),
                        druh,
                    });
                    continue;
                }
                if hl < MAX_HLOUBKA
                    && !n.starts_with('.')
                    && !VYLOUCENE.contains(&n.as_str())
                    && !SKRYTE_VE_STROMU.contains(&n.as_str())
                {
                    fronta.push_back((e.path(), hl + 1));
                }
            } else if je_manifest(&n) {
                soubory.push(e.path());
            }
        }
        soubory.sort();
        for s in soubory {
            if p.manifesty.len() >= MAX_MANIFESTU {
                p.useknuto = true;
                break;
            }
            p.manifesty.push(s);
        }
    }
    p
}

fn relativni(p: &Path, root: &Path) -> String {
    let r = p.strip_prefix(root).unwrap_or(p);
    let s = r.to_string_lossy().replace('\\', "/");
    if s.is_empty() {
        ".".into()
    } else {
        s
    }
}

fn nacti_moduly(id: &str, root: &Path) -> (ModulyDto, Vec<Tezka>) {
    let pr = projdi(root);
    let mut pamet = PametCargo::default();
    let mut manifests = Vec::new();
    for s in &pr.manifesty {
        let n = s
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let m = match n.as_str() {
            "package.json" => npm_manifest(s, root),
            "cargo.toml" => cargo_manifest(s, root, &mut pamet),
            "pom.xml" => java_manifest(s, false),
            "build.gradle" | "build.gradle.kts" => java_manifest(s, true),
            _ => py_manifest(s, root),
        };
        if let Some(mut m) = m {
            m.path = relativni(s, root);
            manifests.push(m);
        }
    }
    (
        ModulyDto {
            id: id.to_string(),
            manifests,
            truncated: pr.useknuto,
            loaded_ts: ted(),
        },
        pr.tezke,
    )
}

// ─────────────────────────────── cache ───────────────────────────────

/// Moduly projektu a jeho těžké složky (pro velikosti).
type ZaznamModulu = (ModulyDto, Vec<Tezka>);

static MODULY: Mutex<Option<HashMap<String, ZaznamModulu>>> = Mutex::new(None);
static FRAMEWORKY_CACHE: Mutex<Option<FrameworkyDto>> = Mutex::new(None);

/// Po novém hledání projektů (Obnovit): staré moduly by tvrdily starý stav.
pub(super) fn vycisti() {
    *MODULY.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *FRAMEWORKY_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn moduly(id: &str, force: bool) -> Result<(ModulyDto, Vec<Tezka>), String> {
    if !force {
        if let Some(m) = MODULY
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(|m| m.get(id).cloned())
        {
            return Ok(m);
        }
    }
    let (root, _) = koren_projektu(id)?;
    let r = nacti_moduly(id, &root);
    MODULY
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(id.to_string(), r.clone());
    Ok(r)
}

// ───────────────────────────── Ve projektech ─────────────────────────────

/// Odpověď `query_dev_project_frameworks`.
#[derive(Debug, Clone, Serialize)]
pub struct FrameworkyDto {
    pub frameworks: Vec<Framework>,
    pub projects_scanned: usize,
    pub scanned_ts: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Framework {
    /// Stabilní: „<ekosystém>:<popisek>“.
    pub id: String,
    pub name: String,
    /// npm | cargo | python | java
    pub ecosystem: &'static str,
    pub uses: Vec<Pouziti>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Pouziti {
    pub project_id: String,
    pub project_name: String,
    pub manifest: String,
    pub package: String,
    /// Nainstalovaná, jinak deklarovaná.
    pub version: Option<String>,
    pub installed: bool,
    pub dev: bool,
}

/// (ekosystém, balík — `*` na konci = začátek jména, popisek).
const FRAMEWORKY: &[(&str, &str, &str)] = &[
    ("npm", "svelte", "Svelte"),
    ("npm", "@sveltejs/kit", "SvelteKit"),
    ("npm", "react", "React"),
    ("npm", "next", "Next.js"),
    ("npm", "vue", "Vue"),
    ("npm", "nuxt", "Nuxt"),
    ("npm", "@angular/core", "Angular"),
    ("npm", "solid-js", "Solid"),
    ("npm", "preact", "Preact"),
    ("npm", "astro", "Astro"),
    ("npm", "lit", "Lit"),
    ("npm", "@tauri-apps/api", "Tauri (JS API)"),
    ("npm", "@tauri-apps/cli", "Tauri CLI"),
    ("npm", "electron", "Electron"),
    ("npm", "vite", "Vite"),
    ("npm", "webpack", "webpack"),
    ("npm", "esbuild", "esbuild"),
    ("npm", "typescript", "TypeScript"),
    ("npm", "tailwindcss", "Tailwind CSS"),
    ("npm", "express", "Express"),
    ("npm", "fastify", "Fastify"),
    ("npm", "@nestjs/core", "NestJS"),
    ("npm", "hono", "Hono"),
    ("npm", "three", "three.js"),
    ("npm", "jquery", "jQuery"),
    ("npm", "vitest", "Vitest"),
    ("npm", "jest", "Jest"),
    ("npm", "eslint", "ESLint"),
    ("npm", "prettier", "Prettier"),
    ("cargo", "tauri", "Tauri"),
    ("cargo", "tokio", "Tokio"),
    ("cargo", "serde", "Serde"),
    ("cargo", "axum", "axum"),
    ("cargo", "actix-web", "Actix Web"),
    ("cargo", "rocket", "Rocket"),
    ("cargo", "warp", "warp"),
    ("cargo", "bevy", "Bevy"),
    ("cargo", "egui", "egui"),
    ("cargo", "eframe", "eframe"),
    ("cargo", "iced", "iced"),
    ("cargo", "windows", "windows-rs"),
    ("cargo", "winapi", "winapi"),
    ("cargo", "clap", "clap"),
    ("cargo", "reqwest", "reqwest"),
    ("cargo", "sqlx", "SQLx"),
    ("cargo", "diesel", "Diesel"),
    ("cargo", "anyhow", "anyhow"),
    ("cargo", "thiserror", "thiserror"),
    ("python", "django", "Django"),
    ("python", "flask", "Flask"),
    ("python", "fastapi", "FastAPI"),
    ("python", "numpy", "NumPy"),
    ("python", "pandas", "pandas"),
    ("python", "torch", "PyTorch"),
    ("python", "tensorflow", "TensorFlow"),
    ("python", "pytest", "pytest"),
    ("python", "sqlalchemy", "SQLAlchemy"),
    ("python", "requests", "Requests"),
    ("java", "org.springframework*", "Spring"),
    ("java", "org.junit*", "JUnit"),
    ("java", "junit:junit", "JUnit"),
    ("java", "com.google.guava:guava", "Guava"),
];

fn ekosystem(kind: &str) -> &'static str {
    match kind {
        "npm" => "npm",
        "cargo" => "cargo",
        "python" => "python",
        _ => "java",
    }
}

/// Který framework z kurátorovaného seznamu tahle závislost je.
fn framework_pro(eko: &str, balik: &str) -> Option<&'static str> {
    let b = if eko == "python" {
        pep503(balik)
    } else {
        balik.to_string()
    };
    FRAMEWORKY
        .iter()
        .find(|(e, p, _)| {
            *e == eko
                && match p.strip_suffix('*') {
                    Some(z) => b.starts_with(z),
                    None => b == *p,
                }
        })
        .map(|(_, _, l)| *l)
}

/// Sloučí moduly projektů do přehledu frameworků (bez I/O — testovatelné).
fn sluc_frameworky(projekty: &[(String, String, ModulyDto)]) -> Vec<Framework> {
    let mut mapa: Vec<Framework> = Vec::new();
    for (pid, pjm, m) in projekty {
        for man in &m.manifests {
            let eko = ekosystem(man.kind);
            for d in &man.deps {
                let Some(label) = framework_pro(eko, &d.name) else {
                    continue;
                };
                let id = format!("{eko}:{label}");
                let f = match mapa.iter().position(|f| f.id == id) {
                    Some(i) => &mut mapa[i],
                    None => {
                        mapa.push(Framework {
                            id,
                            name: label.to_string(),
                            ecosystem: eko,
                            uses: Vec::new(),
                        });
                        mapa.last_mut().expect("právě vloženo")
                    }
                };
                let p = Pouziti {
                    project_id: pid.clone(),
                    project_name: pjm.clone(),
                    manifest: man.path.clone(),
                    package: d.name.clone(),
                    version: d.installed.clone().or_else(|| d.wanted.clone()),
                    installed: d.installed.is_some(),
                    dev: d.section == "dev",
                };
                // Týž projekt se stejnou verzí stačí jednou (workspace, víc manifestů).
                if !f
                    .uses
                    .iter()
                    .any(|u| u.project_id == p.project_id && u.version == p.version)
                {
                    f.uses.push(p);
                }
            }
        }
    }
    for f in mapa.iter_mut() {
        f.uses.sort_by_key(|u| u.project_name.to_lowercase());
    }
    let pocet = |f: &Framework| {
        let mut ids: Vec<&str> = f.uses.iter().map(|u| u.project_id.as_str()).collect();
        ids.dedup();
        ids.len()
    };
    mapa.sort_by(|a, b| {
        pocet(b)
            .cmp(&pocet(a))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    mapa
}

fn frameworky(force: bool) -> FrameworkyDto {
    if !force {
        if let Some(d) = FRAMEWORKY_CACHE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            return d;
        }
    }
    let seznam: Vec<(String, String)> = projekty(false)
        .projects
        .iter()
        .map(|p| (p.id.clone(), p.name.clone()))
        .collect();
    let n = seznam.len();
    let vys: Vec<(String, String, ModulyDto)> = paralelne(seznam, VLAKEN, |(id, jm)| {
        moduly(&id, force).ok().map(|(m, _)| (id, jm, m))
    })
    .into_iter()
    .flatten()
    .collect();
    let d = FrameworkyDto {
        frameworks: sluc_frameworky(&vys),
        projects_scanned: n,
        scanned_ts: ted(),
    };
    *FRAMEWORKY_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some(d.clone());
    d
}

// ───────────────────────────── zdraví ─────────────────────────────

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct AuditPocty {
    pub critical: u32,
    pub high: u32,
    pub moderate: u32,
    pub low: u32,
    pub info: u32,
    pub total: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Zranitelnost {
    pub package: String,
    pub version: Option<String>,
    /// critical | high | moderate | low | info | warning
    pub severity: String,
    pub title: String,
    pub id: Option<String>,
    pub fix: Option<String>,
    pub direct: Option<bool>,
}

/// Odpověď `check_dev_project_audit` (po zámcích).
#[derive(Debug, Clone, Serialize)]
pub struct AuditBlok {
    pub manifest: String,
    /// npm | pnpm | cargo-audit | pip
    pub tool: &'static str,
    pub counts: Option<AuditPocty>,
    pub items: Vec<Zranitelnost>,
    pub error: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Zastarale {
    pub name: String,
    pub current: Option<String>,
    pub wanted: Option<String>,
    pub latest: Option<String>,
}

/// Odpověď `check_dev_project_outdated`.
#[derive(Debug, Clone, Serialize)]
pub struct OutdatedBlok {
    pub manifest: String,
    /// npm | pnpm | pip | cargo
    pub tool: &'static str,
    pub items: Vec<Zastarale>,
    pub error: Option<String>,
    pub note: Option<String>,
}

/// Odpověď `query_dev_project_sizes`.
#[derive(Debug, Clone, Serialize)]
pub struct SlozkaVelikost {
    /// Relativně ke kořeni projektu (zpětná lomítka, jak je bere cmd).
    pub path: String,
    /// node_modules | target | venv
    pub kind: &'static str,
    pub bytes: u64,
    pub files: u64,
    pub truncated: bool,
    /// Úklid do konzole projektu (cwd = kořen); None = cestu nejde bezpečně napsat.
    pub command: Option<String>,
}

fn sev_poradi(s: &str) -> u8 {
    match s {
        "critical" => 0,
        "high" => 1,
        "moderate" => 2,
        "low" => 3,
        "info" => 4,
        _ => 5,
    }
}

/// `npm audit --json` (v2, npm 7+) i `pnpm audit --json` (formát v1 s `advisories`).
fn parse_npm_audit(text: &str) -> Result<(AuditPocty, Vec<Zranitelnost>), String> {
    let v: serde_json::Value =
        serde_json::from_str(text.trim()).map_err(|_| "audit nevrátil JSON".to_string())?;
    if let Some(e) = v.get("error") {
        let s = e
            .get("summary")
            .and_then(|s| s.as_str())
            .or_else(|| e.get("code").and_then(|s| s.as_str()))
            .unwrap_or("audit selhal");
        return Err(s.lines().next().unwrap_or(s).to_string());
    }
    let mut p = AuditPocty::default();
    if let Some(m) = v.pointer("/metadata/vulnerabilities") {
        let g = |k: &str| m.get(k).and_then(|x| x.as_u64()).unwrap_or(0) as u32;
        p = AuditPocty {
            critical: g("critical"),
            high: g("high"),
            moderate: g("moderate"),
            low: g("low"),
            info: g("info"),
            total: 0,
        };
        p.total = m
            .get("total")
            .and_then(|x| x.as_u64())
            .map(|x| x as u32)
            .unwrap_or(p.critical + p.high + p.moderate + p.low + p.info);
    }
    let mut items = Vec::new();
    if let Some(o) = v.get("vulnerabilities").and_then(|x| x.as_object()) {
        for (n, z) in o {
            let via = z.get("via").and_then(|x| x.as_array());
            let prvni = via.and_then(|a| a.iter().find(|x| x.is_object()));
            let title = prvni
                .and_then(|x| x.get("title"))
                .and_then(|x| x.as_str())
                .map(str::to_string)
                .or_else(|| {
                    via.and_then(|a| a.iter().find_map(|x| x.as_str()))
                        .map(|s| format!("přes {s}"))
                })
                .unwrap_or_default();
            let fix = match z.get("fixAvailable") {
                Some(serde_json::Value::Bool(true)) => Some("npm audit fix".to_string()),
                Some(serde_json::Value::Object(f)) => Some(format!(
                    "{}@{}{}",
                    f.get("name").and_then(|x| x.as_str()).unwrap_or(n),
                    f.get("version").and_then(|x| x.as_str()).unwrap_or("?"),
                    if f.get("isSemVerMajor").and_then(|x| x.as_bool()) == Some(true) {
                        " (major)"
                    } else {
                        ""
                    }
                )),
                _ => None,
            };
            items.push(Zranitelnost {
                package: n.clone(),
                version: z.get("range").and_then(|x| x.as_str()).map(str::to_string),
                severity: z
                    .get("severity")
                    .and_then(|x| x.as_str())
                    .unwrap_or("info")
                    .to_string(),
                title,
                id: prvni
                    .and_then(|x| x.get("url"))
                    .and_then(|x| x.as_str())
                    .and_then(|u| u.rsplit('/').next())
                    .map(str::to_string),
                fix,
                direct: z.get("isDirect").and_then(|x| x.as_bool()),
            });
        }
    } else if let Some(o) = v.get("advisories").and_then(|x| x.as_object()) {
        for a in o.values() {
            let s = |k: &str| a.get(k).and_then(|x| x.as_str()).map(str::to_string);
            items.push(Zranitelnost {
                package: s("module_name").unwrap_or_default(),
                version: s("vulnerable_versions"),
                severity: s("severity").unwrap_or_else(|| "info".into()),
                title: s("title").unwrap_or_default(),
                id: s("github_advisory_id").or_else(|| a.get("id").map(|x| x.to_string())),
                fix: s("patched_versions").filter(|p| p != "<0.0.0"),
                direct: None,
            });
        }
    }
    items.sort_by(|a, b| {
        sev_poradi(&a.severity)
            .cmp(&sev_poradi(&b.severity))
            .then_with(|| a.package.cmp(&b.package))
    });
    Ok((p, items))
}

/// `cargo audit --json`.
fn parse_cargo_audit(text: &str) -> Result<(AuditPocty, Vec<Zranitelnost>), String> {
    let v: serde_json::Value =
        serde_json::from_str(text.trim()).map_err(|_| "cargo audit nevrátil JSON".to_string())?;
    let mut items = Vec::new();
    let mut p = AuditPocty::default();
    let polozka = |z: &serde_json::Value, sev: String| -> Zranitelnost {
        let a = z.get("advisory");
        let s = |k: &str| {
            a.and_then(|a| a.get(k))
                .and_then(|x| x.as_str())
                .map(str::to_string)
        };
        let patched: Vec<String> = z
            .pointer("/versions/patched")
            .and_then(|x| x.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        Zranitelnost {
            package: z
                .pointer("/package/name")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            version: z
                .pointer("/package/version")
                .and_then(|x| x.as_str())
                .map(str::to_string),
            severity: sev,
            title: s("title").unwrap_or_default(),
            id: s("id"),
            fix: (!patched.is_empty()).then(|| patched.join(" || ")),
            direct: None,
        }
    };
    for z in v
        .pointer("/vulnerabilities/list")
        .and_then(|x| x.as_array())
        .into_iter()
        .flatten()
    {
        // RustSec závažnost nenese vždy; CVSS řetězec by se musel počítat.
        let sev = z
            .pointer("/advisory/severity")
            .and_then(|x| x.as_str())
            .unwrap_or("high")
            .to_lowercase();
        match sev.as_str() {
            "critical" => p.critical += 1,
            "high" => p.high += 1,
            "medium" | "moderate" => p.moderate += 1,
            "low" => p.low += 1,
            _ => p.info += 1,
        }
        let sev = if sev == "medium" {
            "moderate".into()
        } else {
            sev
        };
        items.push(polozka(z, sev));
    }
    if let Some(w) = v.get("warnings").and_then(|x| x.as_object()) {
        for (druh, seznam) in w {
            for z in seznam.as_array().into_iter().flatten() {
                let mut i = polozka(z, "warning".into());
                if i.title.is_empty() {
                    i.title = druh.clone();
                } else {
                    i.title = format!("{druh}: {}", i.title);
                }
                items.push(i);
            }
        }
    }
    p.total = p.critical + p.high + p.moderate + p.low + p.info;
    Ok((p, items))
}

/// `npm outdated --json` (hodnota je objekt, ve workspace i pole) a
/// `pnpm outdated --format json`.
fn parse_npm_outdated_projekt(text: &str) -> Option<Vec<Zastarale>> {
    let t = text.trim();
    if t.is_empty() {
        return Some(Vec::new());
    }
    let v: serde_json::Value = serde_json::from_str(t).ok()?;
    if v.get("error").is_some() {
        return None;
    }
    let mut out: Vec<Zastarale> = v
        .as_object()?
        .iter()
        .filter_map(|(n, i)| {
            let i = match i {
                serde_json::Value::Array(a) => a.first()?,
                x => x,
            };
            let s = |k: &str| i.get(k).and_then(|x| x.as_str()).map(str::to_string);
            Some(Zastarale {
                name: n.clone(),
                current: s("current"),
                wanted: s("wanted"),
                latest: s("latest"),
            })
        })
        .collect();
    out.sort_by_key(|z| z.name.to_lowercase());
    Some(out)
}

/// `pip list --outdated --format=json`.
fn parse_pip_outdated(text: &str) -> Option<Vec<Zastarale>> {
    let v: serde_json::Value = serde_json::from_str(text.trim()).ok()?;
    let mut out: Vec<Zastarale> = v
        .as_array()?
        .iter()
        .filter_map(|i| {
            let s = |k: &str| i.get(k).and_then(|x| x.as_str()).map(str::to_string);
            Some(Zastarale {
                name: s("name")?,
                current: s("version"),
                wanted: None,
                latest: s("latest_version"),
            })
        })
        .collect();
    out.sort_by_key(|z| z.name.to_lowercase());
    Some(out)
}

/// `npm audit` / `outdated` nad projektem. Projektový .npmrc umí určit
/// program místo gitu a u npm do verze 6 i skript, který npm načte při
/// každém příkazu (onload-script); volba z příkazového řádku má přednost.
fn npm_args(prikaz: &[&str], dir: &Path, tools: &[DevTool]) -> Vec<String> {
    let mut a: Vec<String> = prikaz.iter().map(|s| s.to_string()).collect();
    a.extend(["--prefix".into(), cesta_arg(dir), "--git=git".into()]);
    let exe = exe_nastroje(tools, "npm");
    let stare = tools
        .iter()
        .filter(|t| t.id == "npm")
        .flat_map(|t| &t.installs)
        .find(|i| i.exe == exe)
        .and_then(|i| super::super::hlavni(i.version.as_deref()?))
        .is_some_and(|v| v < 7);
    // Novější npm volbu nezná a varovalo by.
    if stare {
        a.push("--onload-script=".into());
    }
    a
}

/// `pnpm audit` / `outdated` nad projektem bez jeho kódu: háčky
/// z .pnpmfile.cjs a verze pnpm, kterou by si projekt nechal stáhnout
/// (do verze 10 manage-package-manager-versions, od 11 pm-on-fail).
/// Tvar `--config.<nastavení>` pnpm bere u každého příkazu a neznámé
/// nastavení přejde.
fn pnpm_args(prikaz: &[&str], dir: &Path) -> Vec<String> {
    let mut a: Vec<String> = prikaz.iter().map(|s| s.to_string()).collect();
    a.extend([
        "--dir".into(),
        cesta_arg(dir),
        "--config.ignore-pnpmfile=true".into(),
        "--config.manage-package-manager-versions=false".into(),
        "--config.pm-on-fail=ignore".into(),
    ]);
    a
}

/// Proč pnpm nad projektem nespustit: configDependencies instaluje před
/// každým příkazem a vypnout to nejde.
fn pnpm_prekazka(dir: &Path) -> Option<String> {
    let t = dir
        .ancestors()
        .find_map(|d| std::fs::read(d.join("pnpm-workspace.yaml")).ok())?;
    String::from_utf8_lossy(&t).contains("configDependencies").then(|| {
        "pnpm by u tohoto projektu nejdřív instaloval configDependencies — kontrolu pusť v terminálu."
            .into()
    })
}

/// „3.11“ z pyvenv.cfg: jen číslo k porovnání, cestu z něj nebereme.
fn verze_venv(cfg: &str) -> Option<String> {
    cfg.lines().find_map(|r| {
        let (k, v) = r.split_once('=')?;
        matches!(k.trim(), "version" | "version_info").then(|| rada_pythonu(v))?
    })
}

fn rada_pythonu(v: &str) -> Option<String> {
    let mut c = v.trim().split('.');
    let (a, b) = (c.next()?.parse::<u32>().ok()?, c.next()?.parse::<u32>().ok()?);
    Some(format!("{a}.{b}"))
}

/// Python z počítače, kterým přečíst balíčky projektu: nejlíp stejné
/// řady jako jeho prostředí, jinak ten z PATH. Nikdy z projektu ani
/// z jiného virtuálního prostředí — tam mohl přijít s cizím archivem.
fn python_pocitace<'a>(tools: &'a [DevTool], root: &Path, rada: Option<&str>) -> Option<&'a DevInstall> {
    let k = norm(root);
    let vhodne: Vec<&DevInstall> = tools
        .iter()
        .filter(|t| t.id == "python")
        .flat_map(|t| &t.installs)
        .filter(|i| {
            i.problem.is_none()
                && i.exe.as_ref().is_some_and(|e| {
                    !pod(&norm(e), &k)
                        && !e.ancestors().skip(1).take(2).any(|d| d.join("pyvenv.cfg").exists())
                })
        })
        .collect();
    vhodne
        .iter()
        .find(|i| rada.is_some() && i.version.as_deref().and_then(rada_pythonu).as_deref() == rada)
        .or_else(|| vhodne.iter().find(|i| i.active))
        .or_else(|| vhodne.first())
        .copied()
}

/// Balíčky prostředí jen jako data: pip z počítače čte jeho složku.
fn pip_args(venv: &Path) -> Vec<String> {
    let mut a: Vec<String> = [
        "-m",
        "pip",
        "list",
        "--outdated",
        "--format=json",
        "--disable-pip-version-check",
        "--path",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    a.push(cesta_arg(&venv.join(r"Lib\site-packages")));
    a
}

fn cesta_arg(p: &Path) -> String {
    p.to_string_lossy().to_string()
}

/// (manifest, nástroj, argv k spuštění, poznámka místo spuštění nebo
/// k výsledku).
type UlohaZdravi = (
    String,
    &'static str,
    Option<(PathBuf, Vec<String>)>,
    Option<String>,
);

fn audit(id: &str) -> Result<Vec<AuditBlok>, String> {
    let (m, _) = moduly(id, false)?;
    let tools = super::super::detekce(false).tools;
    let npm = exe_nastroje(&tools, "npm");
    let pnpm = exe_nastroje(&tools, "pnpm");
    let env = Prostredi::nacti();
    let cargo_audit = env.cargo_home().join(r"bin\cargo-audit.exe");
    let ma_cargo_audit = cargo_audit.is_file();
    let mut ulohy: Vec<UlohaZdravi> = Vec::new();
    let mut videne: HashSet<String> = HashSet::new();
    for man in &m.manifests {
        match man.kind {
            "npm" => {
                let Some(ld) = &man.lock_dir else {
                    if videne.insert(norm(&man.dir)) {
                        ulohy.push((
                            man.path.clone(),
                            "npm",
                            None,
                            Some(
                                "Bez zámku (package-lock.json) audit nejde — chybí přesné verze."
                                    .into(),
                            ),
                        ));
                    }
                    continue;
                };
                if !videne.insert(norm(ld)) {
                    continue;
                }
                let lock = man.lockfile.clone().unwrap_or_default();
                match man.manager.as_deref() {
                    Some("pnpm") => match &pnpm {
                        Some(p) => {
                            let nejde = pnpm_prekazka(ld);
                            let a = nejde.is_none().then(|| (p.clone(), pnpm_args(&["audit", "--json"], ld)));
                            ulohy.push((lock, "pnpm", a, nejde));
                        }
                        None => ulohy.push((lock, "pnpm", None, Some("pnpm nebyl nalezen.".into()))),
                    },
                    Some("npm") | None => match &npm {
                        Some(p) => ulohy.push((lock, "npm", Some((p.clone(), npm_args(&["audit", "--json"], ld, &tools))), None)),
                        None => ulohy.push((lock, "npm", None, Some("npm nebyl nalezen.".into()))),
                    },
                    Some(x) => ulohy.push((
                        lock,
                        "npm",
                        None,
                        Some(format!("Projekt spravuje {x} — jeho audit WinSent nespouští ({x} audit v terminálu).")),
                    )),
                }
            }
            "cargo" => {
                let Some(ld) = &man.lock_dir else { continue };
                if !videne.insert(norm(ld)) {
                    continue;
                }
                let lock = man.lockfile.clone().unwrap_or_default();
                if ma_cargo_audit {
                    ulohy.push((
                        lock,
                        "cargo-audit",
                        Some((
                            cargo_audit.clone(),
                            vec![
                                "audit".into(),
                                "--json".into(),
                                "--file".into(),
                                cesta_arg(&ld.join("Cargo.lock")),
                            ],
                        )),
                        None,
                    ));
                } else {
                    ulohy.push((lock, "cargo-audit", None, Some("cargo-audit není nainstalovaný (cargo install cargo-audit) — závislosti Rustu WinSent nekontroluje.".into())));
                }
            }
            "python" if videne.insert(format!("py|{}", norm(&man.dir))) => {
                ulohy.push((
                    man.path.clone(),
                    "pip",
                    None,
                    Some("Python: audit WinSent nespouští (pip-audit v terminálu).".into()),
                ));
            }
            _ => {}
        }
    }
    Ok(paralelne(ulohy, 3, |(manifest, tool, prikaz, note)| {
        let Some((exe, args)) = prikaz else {
            return AuditBlok {
                manifest,
                tool,
                counts: None,
                items: Vec::new(),
                error: None,
                note,
            };
        };
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        let v = spust(&exe, &a, Duration::from_secs(90), &env);
        let r = match v {
            None => Err("audit nedoběhl včas".to_string()),
            Some(v) => {
                let p = if tool == "cargo-audit" {
                    parse_cargo_audit(&v.out)
                } else {
                    parse_npm_audit(&v.out)
                };
                p.map_err(|e| {
                    let radek = v.err.lines().map(str::trim).rfind(|l| !l.is_empty());
                    match radek {
                        Some(r) if e.contains("JSON") => format!("{e}: {r}"),
                        _ => e,
                    }
                })
            }
        };
        match r {
            Ok((c, items)) => AuditBlok {
                manifest,
                tool,
                counts: Some(c),
                items,
                error: None,
                note: None,
            },
            Err(e) => AuditBlok {
                manifest,
                tool,
                counts: None,
                items: Vec::new(),
                error: Some(e),
                note: None,
            },
        }
    }))
}

fn zastarale(id: &str) -> Result<Vec<OutdatedBlok>, String> {
    let (root, _) = koren_projektu(id)?;
    let (m, _) = moduly(id, false)?;
    let tools = super::super::detekce(false).tools;
    let npm = exe_nastroje(&tools, "npm");
    let pnpm = exe_nastroje(&tools, "pnpm");
    let env = Prostredi::nacti();
    let mut ulohy: Vec<UlohaZdravi> = Vec::new();
    let mut videne: HashSet<String> = HashSet::new();
    let mut cargo = false;
    for man in &m.manifests {
        match man.kind {
            "npm" => {
                if !videne.insert(norm(&man.dir)) {
                    continue;
                }
                if man.notes.iter().any(|n| n.contains("node_modules")) {
                    ulohy.push((
                        man.path.clone(),
                        "npm",
                        None,
                        Some("Závislosti nejsou nainstalované — není s čím porovnat.".into()),
                    ));
                    continue;
                }
                match (man.manager.as_deref(), &pnpm, &npm) {
                    (Some("pnpm"), Some(p), _) => {
                        let nejde = pnpm_prekazka(&man.dir);
                        let a = nejde
                            .is_none()
                            .then(|| (p.clone(), pnpm_args(&["outdated", "--format", "json"], &man.dir)));
                        ulohy.push((man.path.clone(), "pnpm", a, nejde));
                    }
                    (Some("pnpm"), None, _) => ulohy.push((
                        man.path.clone(),
                        "pnpm",
                        None,
                        Some("pnpm nebyl nalezen.".into()),
                    )),
                    (_, _, Some(n)) => ulohy.push((
                        man.path.clone(),
                        "npm",
                        Some((n.clone(), npm_args(&["outdated", "--json"], &man.dir, &tools))),
                        None,
                    )),
                    _ => ulohy.push((
                        man.path.clone(),
                        "npm",
                        None,
                        Some("npm nebyl nalezen.".into()),
                    )),
                }
            }
            "python" => {
                let Some(v) = &man.venv else {
                    if videne.insert(format!("py|{}", norm(&man.dir))) {
                        ulohy.push((man.path.clone(), "pip", None, Some("Bez virtuálního prostředí projektu WinSent pip nespouští (globální Python by ukázal cizí balíčky).".into())));
                    }
                    continue;
                };
                if !videne.insert(norm(v)) {
                    continue;
                }
                let rada = std::fs::read_to_string(v.join("pyvenv.cfg"))
                    .ok()
                    .and_then(|t| verze_venv(&t));
                let Some((i, py)) = python_pocitace(&tools, &root, rada.as_deref())
                    .and_then(|i| Some((i, i.exe.clone()?)))
                else {
                    ulohy.push((man.path.clone(), "pip", None, Some("Python v počítači nebyl nalezen a ten přibalený v projektu WinSent nespouští.".into())));
                    continue;
                };
                // Jiná řada Pythonu může mít jiné nejnovější verze.
                let ma = i.version.as_deref().and_then(rada_pythonu);
                let note = match (&rada, &ma) {
                    (Some(r), Some(m)) if r != m => Some(format!(
                        "Porovnáno Pythonem {m} z počítače, prostředí projektu má {r}."
                    )),
                    _ => None,
                };
                ulohy.push((man.path.clone(), "pip", Some((py, pip_args(v))), note));
            }
            "cargo" => cargo = true,
            _ => {}
        }
    }
    if cargo {
        ulohy.push((
            "Cargo.toml".into(),
            "cargo",
            None,
            Some("Pro Rust WinSent novější verze nezjišťuje — v terminálu: cargo update --dry-run (nebo cargo outdated).".into()),
        ));
    }
    Ok(paralelne(ulohy, 3, |(manifest, tool, prikaz, note)| {
        let Some((exe, args)) = prikaz else {
            return OutdatedBlok {
                manifest,
                tool,
                items: Vec::new(),
                error: None,
                note,
            };
        };
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        let r = match spust(&exe, &a, Duration::from_secs(90), &env) {
            None => Err("nedoběhlo včas".to_string()),
            Some(v) => {
                let p = if tool == "pip" {
                    parse_pip_outdated(&v.out)
                } else {
                    parse_npm_outdated_projekt(&v.out)
                };
                p.ok_or_else(|| {
                    v.err
                        .lines()
                        .map(str::trim)
                        .rfind(|l| !l.is_empty())
                        .unwrap_or("výstup nejde přečíst")
                        .to_string()
                })
            }
        };
        match r {
            Ok(items) => OutdatedBlok {
                manifest,
                tool,
                items,
                error: None,
                note,
            },
            Err(e) => OutdatedBlok {
                manifest,
                tool,
                items: Vec::new(),
                error: Some(e),
                note: None,
            },
        }
    }))
}

/// Příkaz úklidu pro konzoli projektu (cwd = kořen). Cesta s `%`, `^`
/// nebo `!` by se v cmd rozbalila — pak se nic nenabízí.
fn prikaz_uklidu(t: &Tezka, root: &Path) -> Option<String> {
    let rel = t
        .cesta
        .strip_prefix(root)
        .ok()?
        .to_string_lossy()
        .to_string();
    if rel.is_empty() || rel.contains(['%', '^', '!', '"']) {
        return None;
    }
    let q = |s: &str| {
        if s.contains([' ', '&', '(', ')', ',', ';', '=']) {
            format!("\"{s}\"")
        } else {
            s.to_string()
        }
    };
    Some(match t.druh {
        "target" => {
            let rodic = t.cesta.parent()?;
            if norm(rodic) == norm(root) {
                "cargo clean".to_string()
            } else {
                let r = rodic.strip_prefix(root).ok()?.join("Cargo.toml");
                format!("cargo clean --manifest-path {}", q(&r.to_string_lossy()))
            }
        }
        _ => format!("rd /s /q {}", q(&rel)),
    })
}

fn velikosti_projektu(id: &str) -> Result<Vec<SlozkaVelikost>, String> {
    let (root, _) = koren_projektu(id)?;
    let (_, tezke) = moduly(id, false)?;
    Ok(paralelne(tezke, 3, |t| {
        let (bytes, files, truncated) =
            super::super::knihovny::velikost_slozky(&t.cesta, Duration::from_secs(15), 3_000_000);
        SlozkaVelikost {
            path: t
                .cesta
                .strip_prefix(&root)
                .map(|r| r.to_string_lossy().to_string())
                .unwrap_or_else(|_| zobraz_cestu(&t.cesta)),
            kind: t.druh,
            bytes,
            files,
            truncated,
            command: prikaz_uklidu(&t, &root),
        }
    }))
}

// ─────────────────────────── Tauri příkazy ───────────────────────────

/// Deklarované závislosti projektu a jejich nainstalované verze.
#[tauri::command]
pub async fn query_dev_project_modules(
    id: String,
    force: Option<bool>,
) -> Result<ModulyDto, String> {
    let force = force.unwrap_or(false);
    crate::v_poolu(move || moduly(&id, force).map(|(m, _)| m)).await?
}

/// Frameworky a knihovny napříč místními projekty (Knihovny → Ve projektech).
#[tauri::command]
pub async fn query_dev_project_frameworks(force: Option<bool>) -> Result<FrameworkyDto, String> {
    let force = force.unwrap_or(false);
    crate::v_poolu(move || frameworky(force)).await
}

/// Zranitelnosti závislostí (npm/pnpm audit, cargo audit). Jde na síť — jen na kliknutí.
#[tauri::command]
pub async fn check_dev_project_audit(id: String) -> Result<Vec<AuditBlok>, String> {
    crate::v_poolu(move || audit(&id)).await?
}

/// Zastaralé balíčky projektu (npm/pnpm outdated, pip nad jeho venv). Jde na síť.
#[tauri::command]
pub async fn check_dev_project_outdated(id: String) -> Result<Vec<OutdatedBlok>, String> {
    crate::v_poolu(move || zastarale(&id)).await?
}

/// Velikost node_modules / target / venv v projektu a příkaz k úklidu.
#[tauri::command]
pub async fn query_dev_project_sizes(id: String) -> Result<Vec<SlozkaVelikost>, String> {
    crate::v_poolu(move || velikosti_projektu(&id)).await?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(jm: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("winsent-mod-{jm}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn toml_zakladni() {
        let t = "# komentář\n[package]\nname = \"ui\" # za hodnotou\nversion.workspace = true\n\n[dependencies]\nserde = { workspace = true, features = [\n  \"derive\", # uvnitř pole\n  \"rc\",\n] }\nwin-sys = { path = \"../win-sys\" }\ntauri = \"2\"\n'quoted.key' = '1.0'\n\n[dependencies.windows]\nworkspace = true\nfeatures = [\n    \"Win32_Foundation\",\n]\n\n[target.'cfg(windows)'.dev-dependencies]\ntempfile = \"3\"\n";
        let c = parse_cargo_toml(t);
        assert_eq!(c.name.as_deref(), Some("ui"));
        assert!(!c.workspace);
        let d = |n: &str| c.deps.iter().find(|(_, x, _)| x == n).unwrap();
        assert!(d("serde").2.workspace);
        assert_eq!(d("win-sys").2.path.as_deref(), Some("../win-sys"));
        assert_eq!(d("tauri").2.version.as_deref(), Some("2"));
        assert_eq!(d("quoted.key").2.version.as_deref(), Some("1.0"));
        assert!(d("windows").2.workspace);
        assert_eq!(d("tempfile").0, "dev");
        assert_eq!(c.deps.len(), 6);
    }

    #[test]
    fn toml_retezce() {
        let z = parse_toml("a = \"x\\\"y # ne\"\nb = '''\nvíce\nřádků'''\nc = 1979-05-27\n[[package]]\nname = \"p\"\n[[package]]\nname = \"q\"\n");
        assert_eq!(z[0].v, Tv::S("x\"y # ne".into()));
        assert_eq!(z[1].v, Tv::S("více\nřádků".into()));
        assert_eq!(z[2].v, Tv::N("1979-05-27".into()));
        assert_ne!(z[3].blok, z[4].blok);
    }

    #[test]
    fn cargo_lock_a_workspace() {
        let root = tmp("cargo");
        std::fs::create_dir_all(root.join("crates/ui")).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/*\"]\n\n[workspace.dependencies]\nserde = { version = \"1.0\", features = [\"derive\"] }\nsyn = \"1\"\n",
        )
        .unwrap();
        std::fs::write(
            root.join("crates/ui/Cargo.toml"),
            "[package]\nname = \"ui\"\n\n[dependencies]\nserde = { workspace = true }\nsyn.workspace = true\nmuj = { package = \"skutecny\", version = \"0.3\" }\nchybi = \"2\"\nmistni = { path = \"../mistni\" }\n",
        )
        .unwrap();
        std::fs::write(
            root.join("Cargo.lock"),
            "version = 4\n\n[[package]]\nname = \"serde\"\nversion = \"1.0.210\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n\n[[package]]\nname = \"syn\"\nversion = \"1.0.109\"\nsource = \"registry+x\"\n\n[[package]]\nname = \"syn\"\nversion = \"2.0.87\"\nsource = \"registry+x\"\n\n[[package]]\nname = \"skutecny\"\nversion = \"0.3.4\"\nsource = \"registry+x\"\n\n[[package]]\nname = \"mistni\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        let (m, _) = nacti_moduly("x", &root);
        let ui = m
            .manifests
            .iter()
            .find(|x| x.path == "crates/ui/Cargo.toml")
            .unwrap();
        assert_eq!(ui.lockfile.as_deref(), Some("Cargo.lock"));
        let d = |n: &str| ui.deps.iter().find(|x| x.name == n).unwrap().clone();
        assert_eq!(d("serde").installed.as_deref(), Some("1.0.210"));
        assert_eq!(d("serde").wanted.as_deref(), Some("1.0"));
        assert_eq!(d("serde").status, "ok");
        // Dvě verze v zámku: vybere se ta, která splní požadavek.
        assert_eq!(d("syn").installed.as_deref(), Some("1.0.109"));
        assert_eq!(d("muj").installed.as_deref(), Some("0.3.4"));
        assert_eq!(d("chybi").status, "missing");
        assert_eq!(d("mistni").status, "local");
        let ws = m.manifests.iter().find(|x| x.path == "Cargo.toml").unwrap();
        assert!(ws.deps.iter().all(|d| d.section == "workspace"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn npm_deklarace_a_node_modules() {
        let root = tmp("npm");
        let ui = root.join("web");
        std::fs::create_dir_all(ui.join("node_modules/svelte")).unwrap();
        std::fs::create_dir_all(root.join("node_modules/@sveltejs/kit")).unwrap();
        std::fs::create_dir_all(ui.join("node_modules/stara")).unwrap();
        std::fs::write(
            ui.join("package.json"),
            r#"{"name":"web","dependencies":{"svelte":"^5.0.0","stara":"^2","nic":"1.x","../../ven":"1"},"devDependencies":{"@sveltejs/kit":"^2","lokal":"workspace:*"}}"#,
        )
        .unwrap();
        std::fs::write(
            ui.join("node_modules/svelte/package.json"),
            r#"{"version":"5.1.3"}"#,
        )
        .unwrap();
        std::fs::write(
            ui.join("node_modules/stara/package.json"),
            r#"{"version":"1.9.0"}"#,
        )
        .unwrap();
        std::fs::write(
            root.join("node_modules/@sveltejs/kit/package.json"),
            r#"{"version":"2.8.0"}"#,
        )
        .unwrap();
        std::fs::write(ui.join("bun.lock"), "{}").unwrap();
        let (m, _) = nacti_moduly("x", &root);
        let man = &m.manifests[0];
        assert_eq!(man.path, "web/package.json");
        assert_eq!(man.manager.as_deref(), Some("bun"));
        assert_eq!(man.lockfile.as_deref(), Some("web/bun.lock"));
        let d = |n: &str| man.deps.iter().find(|x| x.name == n).unwrap().clone();
        assert_eq!(
            (d("svelte").installed.as_deref(), d("svelte").status),
            (Some("5.1.3"), "ok")
        );
        assert_eq!(d("@sveltejs/kit").installed.as_deref(), Some("2.8.0"));
        assert_eq!(d("@sveltejs/kit").section, "dev");
        assert_eq!(d("stara").status, "mismatch");
        assert_eq!(d("nic").status, "missing");
        assert_eq!(d("../../ven").installed, None);
        assert_eq!(d("lokal").status, "missing");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn requirements_a_pyproject() {
        let r = parse_requirements("# hlavička\nDjango>=4.2,<5 # web\nrequests[socks] == 2.31.0 ; python_version > \"3.7\"\n-r dev.txt\n-e .\nnumpy\nhttps://example.com/x.whl\n");
        assert_eq!(
            r,
            vec![
                ("Django".into(), Some(">=4.2,<5".into())),
                ("requests".into(), Some("==2.31.0".into())),
                ("numpy".into(), None),
            ]
        );
        let (n, d) = parse_pyproject("[project]\nname = \"app\"\ndependencies = [\n  \"fastapi>=0.110\",\n  \"pydantic\",\n]\n[project.optional-dependencies]\ndocs = [\"mkdocs\"]\n[dependency-groups]\ndev = [\"pytest>=8\", {include-group = \"x\"}]\n[tool.poetry.dependencies]\npython = \"^3.11\"\nflask = \"^3.0\"\nsqlalchemy = { version = \"^2.0\", extras = [\"asyncio\"] }\n[tool.poetry.group.test.dependencies]\nhypothesis = \"*\"\n");
        assert_eq!(n.as_deref(), Some("app"));
        let jm: Vec<(&str, &str)> = d.iter().map(|(s, n, _, _)| (*s, n.as_str())).collect();
        assert_eq!(
            jm,
            vec![
                ("prod", "fastapi"),
                ("prod", "pydantic"),
                ("optional", "mkdocs"),
                ("dev", "pytest"),
                ("prod", "flask"),
                ("prod", "sqlalchemy"),
                ("dev", "hypothesis"),
            ]
        );
        assert_eq!(d[5].2.as_deref(), Some("^2.0"));
        assert_eq!(pep503("Foo_Bar.baz"), "foo-bar-baz");
    }

    #[test]
    fn z_projektu_se_nic_nespousti() {
        use super::super::super::tests::inst;
        let root = tmp("cizi");
        let venv = root.join(".venv");
        std::fs::create_dir_all(venv.join("Scripts")).unwrap();
        std::fs::write(venv.join("pyvenv.cfg"), "home = C:\\Zlo\nversion = 3.11.4\n").unwrap();
        let cizi = tmp("cizi-venv");
        std::fs::create_dir_all(cizi.join("Scripts")).unwrap();
        std::fs::write(cizi.join("pyvenv.cfg"), "").unwrap();
        let py = |p: &Path, v: &str, active: bool| DevInstall {
            active,
            ..inst(v, &p.to_string_lossy(), None, Some(v))
        };
        let nastroj = |installs: Vec<DevInstall>| {
            vec![DevTool { id: "python".into(), category: "lang".into(), name: "Python".into(), installs }]
        };
        let z_projektu = venv.join(r"Scripts\python.exe");
        let z_jineho = cizi.join(r"Scripts\python.exe");
        let mut vse = vec![py(&z_projektu, "3.11.4", true), py(&z_jineho, "3.11.4", true)];
        assert!(python_pocitace(&nastroj(vse.clone()), &root, Some("3.11")).is_none());
        vse.push(py(Path::new(r"C:\Py312\python.exe"), "3.12.1", true));
        vse.push(py(Path::new(r"C:\Py311\python.exe"), "3.11.9", false));
        let t = nastroj(vse);
        let verze = |r: Option<&str>| python_pocitace(&t, &root, r).unwrap().version.clone().unwrap();
        assert_eq!(verze(Some("3.11")), "3.11.9");
        assert_eq!(verze(Some("3.9")), "3.12.1");
        assert_eq!(verze(None), "3.12.1");
        assert_eq!(verze_venv("home = x\nversion_info = 3.10.2.final.0\n").as_deref(), Some("3.10"));
        assert_eq!(verze_venv("home = x"), None);
        assert!(pip_args(&venv).ends_with(&["--path".into(), cesta_arg(&venv.join(r"Lib\site-packages"))]));

        // Háčky a vlastní pnpm projektu jsou vypnuté u obou příkazů.
        let a = pnpm_args(&["audit", "--json"], &root);
        assert!(a.contains(&"--config.ignore-pnpmfile=true".to_string()));
        assert_eq!(pnpm_prekazka(&root), None);
        std::fs::write(root.join("pnpm-workspace.yaml"), "configDependencies:\n  x: 1.0.0\n").unwrap();
        assert!(pnpm_prekazka(&root.join(".venv")).is_some());

        // Volbu starého npm nové npm nedostane.
        let npm = |v: &str| {
            let mut t = nastroj(vec![inst("n", r"C:\nodejs\npm.cmd", None, Some(v))]);
            t[0].id = "npm".into();
            npm_args(&["audit", "--json"], &root, &t)
        };
        assert!(npm("6.14.18").contains(&"--onload-script=".to_string()));
        assert_eq!(npm("11.2.0").last().unwrap(), "--git=git");
        for d in [root, cizi] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn python_venv_verze() {
        let root = tmp("py");
        let sp = root.join(r".venv\Lib\site-packages");
        std::fs::create_dir_all(sp.join("Django-4.2.7.dist-info")).unwrap();
        std::fs::create_dir_all(sp.join("typing_extensions-4.9.0.dist-info")).unwrap();
        std::fs::write(root.join(".venv/pyvenv.cfg"), "home = x").unwrap();
        std::fs::write(
            root.join("requirements.txt"),
            "django>=5\ntyping-extensions\nchybi\n",
        )
        .unwrap();
        let (m, tezke) = nacti_moduly("x", &root);
        let d = &m.manifests[0].deps;
        assert_eq!(
            (d[0].installed.as_deref(), d[0].status),
            (Some("4.2.7"), "mismatch")
        );
        assert_eq!(d[1].installed.as_deref(), Some("4.9.0"));
        assert_eq!(d[2].status, "missing");
        assert_eq!(tezke.len(), 1);
        assert_eq!(tezke[0].druh, "venv");
        assert_eq!(
            prikaz_uklidu(&tezke[0], &root).as_deref(),
            Some("rd /s /q .venv")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn pom_a_gradle() {
        let (a, d) = parse_pom("<project><artifactId>app</artifactId><version>1.2</version><properties><junit.version>5.10.1</junit.version></properties><!-- <dependency><groupId>x</groupId><artifactId>y</artifactId></dependency> --><dependencyManagement><dependencies><dependency><groupId>bom</groupId><artifactId>b</artifactId><version>1</version></dependency></dependencies></dependencyManagement><dependencies><dependency><groupId>org.springframework.boot</groupId><artifactId>spring-boot-starter-web</artifactId></dependency><dependency><groupId>org.junit.jupiter</groupId><artifactId>junit-jupiter</artifactId><version>${junit.version}</version><scope>test</scope></dependency></dependencies></project>");
        assert_eq!(a.as_deref(), Some("app"));
        assert_eq!(
            d,
            vec![
                (
                    "prod",
                    "org.springframework.boot:spring-boot-starter-web".into(),
                    None
                ),
                (
                    "dev",
                    "org.junit.jupiter:junit-jupiter".into(),
                    Some("5.10.1".into())
                ),
            ]
        );
        let g = parse_gradle("dependencies {\n  implementation 'com.google.guava:guava:33.0.0-jre'\n  testImplementation(\"org.junit.jupiter:junit-jupiter:5.10.1\")\n  implementation(libs.foo)\n  implementationX 'a:b:c'\n}\n");
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].1, "com.google.guava:guava");
        assert_eq!(g[1].0, "dev");
        assert_eq!(java_stazeno(Path::new("C:\\x"), false, "a:..", "1"), None);
    }

    #[test]
    fn frameworky_slouceni() {
        let man = |path: &str, deps: Vec<(&str, Option<&str>)>| Manifest {
            kind: "npm",
            path: path.into(),
            name: None,
            manager: None,
            lockfile: None,
            deps: deps
                .into_iter()
                .map(|(n, v)| Modul {
                    name: n.into(),
                    section: "prod",
                    wanted: Some("^1".into()),
                    installed: v.map(str::to_string),
                    status: "ok",
                    note: None,
                })
                .collect(),
            notes: Vec::new(),
            dir: PathBuf::new(),
            lock_dir: None,
            venv: None,
        };
        let dto = |m: Vec<Manifest>| ModulyDto {
            id: String::new(),
            manifests: m,
            truncated: false,
            loaded_ts: 0,
        };
        let f = sluc_frameworky(&[
            (
                "a".into(),
                "Alfa".into(),
                dto(vec![man(
                    "package.json",
                    vec![("svelte", Some("5.1.0")), ("lodash", None)],
                )]),
            ),
            (
                "b".into(),
                "Beta".into(),
                dto(vec![man(
                    "x/package.json",
                    vec![("svelte", None), ("react", Some("18.3.1"))],
                )]),
            ),
        ]);
        assert_eq!(f[0].name, "Svelte");
        assert_eq!(f[0].uses.len(), 2);
        assert_eq!(f[0].uses[1].version.as_deref(), Some("^1"));
        assert!(!f[0].uses[1].installed);
        assert!(f.iter().any(|x| x.name == "React"));
        assert!(!f.iter().any(|x| x.name == "lodash"));
        assert_eq!(
            framework_pro("java", "org.springframework.boot:x"),
            Some("Spring")
        );
        assert_eq!(framework_pro("python", "Django"), Some("Django"));
    }

    #[test]
    fn audit_npm_v2_a_pnpm() {
        let t = r#"{"auditReportVersion":2,"vulnerabilities":{"nanoid":{"name":"nanoid","severity":"moderate","isDirect":false,"via":[{"source":1,"name":"nanoid","title":"Predictable results","url":"https://github.com/advisories/GHSA-mwcw-c2x4-8c55","severity":"moderate","range":"<3.3.8"}],"range":"<3.3.8","fixAvailable":true},"vite":{"name":"vite","severity":"high","isDirect":true,"via":["esbuild"],"range":"<=6.1.6","fixAvailable":{"name":"vite","version":"6.4.1","isSemVerMajor":true}}},"metadata":{"vulnerabilities":{"info":0,"low":0,"moderate":1,"high":1,"critical":0,"total":2}}}"#;
        let (p, i) = parse_npm_audit(t).unwrap();
        assert_eq!((p.moderate, p.high, p.total), (1, 1, 2));
        assert_eq!(i[0].package, "vite");
        assert_eq!(i[0].fix.as_deref(), Some("vite@6.4.1 (major)"));
        assert_eq!(i[0].title, "přes esbuild");
        assert_eq!(i[1].id.as_deref(), Some("GHSA-mwcw-c2x4-8c55"));
        assert!(parse_npm_audit(r#"{"error":{"code":"ENOLOCK","summary":"This command requires an existing lockfile."}}"#).is_err());
        let (p, i) = parse_npm_audit(r#"{"advisories":{"1":{"module_name":"lodash","severity":"high","title":"Prototype Pollution","vulnerable_versions":"<4.17.21","patched_versions":">=4.17.21","github_advisory_id":"GHSA-x"}},"metadata":{"vulnerabilities":{"high":1}}}"#).unwrap();
        assert_eq!((p.high, p.total), (1, 1));
        assert_eq!(i[0].fix.as_deref(), Some(">=4.17.21"));
    }

    #[test]
    fn audit_cargo() {
        let t = r#"{"database":{},"lockfile":{"dependency-count":3},"vulnerabilities":{"found":true,"count":1,"list":[{"advisory":{"id":"RUSTSEC-2023-0001","package":"tokio","title":"reject_remote_clients","url":"https://x"},"versions":{"patched":[">=1.18.4"],"unaffected":[]},"package":{"name":"tokio","version":"1.18.0"}}]},"warnings":{"unmaintained":[{"kind":"unmaintained","package":{"name":"atty","version":"0.2.14"},"advisory":{"id":"RUSTSEC-2024-0375","title":"atty is unmaintained"}}]}}"#;
        let (p, i) = parse_cargo_audit(t).unwrap();
        assert_eq!(p.total, 1);
        assert_eq!(i.len(), 2);
        assert_eq!(i[0].fix.as_deref(), Some(">=1.18.4"));
        assert_eq!(i[1].severity, "warning");
        assert_eq!(i[1].title, "unmaintained: atty is unmaintained");
    }

    #[test]
    fn outdated_npm_a_pip() {
        let n = parse_npm_outdated_projekt(r#"{"vite":{"current":"5.4.0","wanted":"5.4.11","latest":"6.0.3","dependent":"ui"},"svelte":[{"current":"5.0.0","wanted":"5.1.0","latest":"5.1.0"}]}"#).unwrap();
        assert_eq!(n[0].name, "svelte");
        assert_eq!(n[1].latest.as_deref(), Some("6.0.3"));
        assert_eq!(parse_npm_outdated_projekt(""), Some(Vec::new()));
        let p = parse_pip_outdated(r#"[{"name":"pip","version":"23.0","latest_version":"24.3.1","latest_filetype":"wheel"}]"#).unwrap();
        assert_eq!(
            (p[0].current.as_deref(), p[0].latest.as_deref()),
            (Some("23.0"), Some("24.3.1"))
        );
    }

    /// Moduly tohohle repozitáře (jen čtení souborů).
    /// `cargo test -p ui -- --ignored moduly_naostro --nocapture`
    #[test]
    #[ignore]
    fn moduly_naostro() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(r"..\..\..");
        let root = std::fs::canonicalize(root).unwrap();
        let t = Instant::now();
        let (m, tezke) = nacti_moduly("x", &root);
        for man in &m.manifests {
            println!(
                "{} [{:?} {:?}] {} závislostí",
                man.path,
                man.manager,
                man.lockfile,
                man.deps.len()
            );
            for d in man.deps.iter().filter(|d| d.status != "ok") {
                println!(
                    "   {} {:?} → {:?} {} {:?}",
                    d.name, d.wanted, d.installed, d.status, d.note
                );
            }
        }
        for x in &tezke {
            println!("těžká: {} {:?}", x.druh, prikaz_uklidu(x, &root));
        }
        println!("{:?}, useknuto {}", t.elapsed(), m.truncated);
        assert!(m.manifests.iter().any(|x| x
            .deps
            .iter()
            .any(|d| d.name == "svelte" && d.installed.is_some())));
    }

    #[test]
    fn uklid_prikazy() {
        let root = PathBuf::from(r"C:\p");
        let t = |c: &str, d| Tezka {
            cesta: PathBuf::from(c),
            druh: d,
        };
        assert_eq!(
            prikaz_uklidu(&t(r"C:\p\target", "target"), &root).as_deref(),
            Some("cargo clean")
        );
        assert_eq!(
            prikaz_uklidu(&t(r"C:\p\tools\x y\target", "target"), &root).as_deref(),
            Some("cargo clean --manifest-path \"tools\\x y\\Cargo.toml\"")
        );
        assert_eq!(
            prikaz_uklidu(&t(r"C:\p\web\node_modules", "node_modules"), &root).as_deref(),
            Some(r"rd /s /q web\node_modules")
        );
        assert_eq!(
            prikaz_uklidu(&t(r"C:\p\a%PATH%\node_modules", "node_modules"), &root),
            None
        );
    }
}
