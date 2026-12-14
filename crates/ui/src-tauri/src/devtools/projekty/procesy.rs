//! Dev tools → Projekty: programy, které z projektu právě běží (dev
//! server, watcher, `cargo run`, skript v Pythonu…).
//!
//! Seznam procesů je ten, který UI dostává od služby (`query_procs` —
//! identita aplikace pro odkaz do Procesů). Párování jen čte, a jen
//! u procesů uživatele (jeho relace, ne SYSTEM/služby): proces patří
//! k projektu, když jeho exe leží v kořeni projektu, nebo když jeho
//! příkazová řádka odkazuje na kořen projektu (`node …\projekt\server.js`).
//! Příkazová řádka se do UI neposílá — jen jméno a cesta uvnitř projektu.
//! Na otevření projektu a na tlačítko, nikdy sama.

use super::*;

/// Proces, který patří k projektu.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ProcesProjektu {
    pub pid: u32,
    pub name: String,
    /// Identita aplikace ze služby — odkaz do Procesů (`/tasks?hl=`).
    pub identity_key: String,
    pub app_name: String,
    /// exe = program leží v projektu, cmd = příkazová řádka na něj odkazuje.
    pub why: &'static str,
    /// Cesta uvnitř projektu (`target\debug\app.exe`, `server.js`).
    pub detail: Option<String>,
    pub cpu_pct: f32,
    pub ws_bytes: u64,
}

/// Procesy, které nikdo za „program projektu“ nepovažuje: editory se
/// složkou projektu na řádce, pomocné procesy Chromia/Electronu.
const NE: &[&str] = &[
    "code.exe",
    "cursor.exe",
    "vscodium.exe",
    "windsurf.exe",
    "devenv.exe",
    "explorer.exe",
    "conhost.exe",
];

/// Malá písmena po znacích, `/` → `\`. Každý znak na právě jeden, takže
/// index do výsledku je index i do původního textu — na obou stranách
/// porovnání stejné skládání (`str::to_lowercase` dělá z „İ“ dva znaky).
fn male(s: &str) -> Vec<char> {
    s.chars()
        .map(|c| {
            let c = if c == '/' { '\\' } else { c };
            c.to_lowercase().next().unwrap_or(c)
        })
        .collect()
}

/// Kořen pro porovnání: `male`, bez `\\?\` a koncových lomítek.
fn koren_znaky(root: &str) -> Vec<char> {
    let mut r = male(root);
    if r.starts_with(&['\\', '\\', '?', '\\']) {
        r.drain(..4);
    }
    while r.last() == Some(&'\\') {
        r.pop();
    }
    r
}

/// Cesta uvnitř projektu s rozpuštěnými `.` a `..`; None = vede ven.
fn uvnitr(rel: &str) -> Option<String> {
    let mut casti: Vec<&str> = Vec::new();
    for c in rel.split(['\\', '/']) {
        match c {
            "" | "." => {}
            ".." => {
                casti.pop()?;
            }
            _ => casti.push(c),
        }
    }
    Some(casti.join("\\"))
}

/// Pomocný proces Chromia/Electronu (`--type=renderer` …), ne program projektu.
fn pomocny_chromium(cmd: &str) -> bool {
    const TYPY: &[&str] = &[
        "renderer", "gpu-process", "utility", "crashpad-handler", "zygote",
        "broker", "ppapi", "ppapi-broker", "plugin", "service",
    ];
    cmd.match_indices(" --type=").any(|(i, m)| {
        let zbytek = &cmd[i + m.len()..];
        let hodnota = zbytek.split([' ', '"']).next().unwrap_or("");
        TYPY.contains(&hodnota)
    })
}

/// Patří proces k projektu? `root` = kořen projektu, `exe` = cesta
/// k image, `cmd` = příkazová řádka. Vrací (proč, cesta uvnitř).
pub(super) fn sedi(root: &str, exe: Option<&str>, cmd: Option<&str>) -> Option<(&'static str, Option<String>)> {
    let r = koren_znaky(root);
    if r.len() < 3 {
        return None;
    }
    if let Some(e) = exe {
        let e = e.strip_prefix(r"\\?\").unwrap_or(e);
        let orig: Vec<char> = e.chars().collect();
        let c = male(e);
        if c.len() >= r.len() && c[..r.len()] == r[..] && c.get(r.len()).is_none_or(|z| *z == '\\') {
            let rel: String = orig[r.len()..].iter().collect();
            if let Some(rel) = uvnitr(&rel) {
                return Some(("exe", Some(rel).filter(|r| !r.is_empty())));
            }
        }
    }
    let cmd = cmd?;
    if pomocny_chromium(cmd) {
        return None;
    }
    let orig: Vec<char> = cmd.chars().collect();
    let c = male(cmd);
    let oddelovac = |ch: char| matches!(ch, '"' | '\'' | ' ' | '=' | ',' | ';' | '\t');
    let mut i = 0;
    while i + r.len() <= c.len() {
        if c[i..i + r.len()] == r[..] {
            let pred_ok = i == 0 || oddelovac(c[i - 1]);
            let za = c.get(i + r.len()).copied();
            let za_ok = za.is_none_or(|z| z == '\\' || oddelovac(z));
            if pred_ok && za_ok {
                // Konec tokenu: uvozovka, nebo mezera mimo uvozovky.
                let v_uvozovkach = i > 0 && c[i - 1] == '"';
                let mut k = i + r.len();
                while k < c.len() && c[k] != '"' && (v_uvozovkach || c[k] != ' ') {
                    k += 1;
                }
                let rel: String = orig[i + r.len()..k].iter().collect();
                // `…\app\..\shared\x.js` z projektu vede ven: hledat dál.
                if let Some(rel) = uvnitr(&rel) {
                    return Some(("cmd", Some(rel).filter(|r| !r.is_empty())));
                }
            }
        }
        i += 1;
    }
    None
}

fn procesy_projektu(id: &str) -> Result<Vec<ProcesProjektu>, String> {
    let (root, _) = koren_projektu(id)?;
    // Původní cesta, ne `norm`: skládá ji `sedi` stejně jako řádku.
    let r = root.to_string_lossy().to_string();
    let seznam = crate::roura::volej(ipc::client::query_procs)
        .map_err(|e| format!("Seznam procesů od služby nejde načíst: {e}"))?;
    let ja = std::process::id();
    let relace = seznam.iter().find(|p| p.pid == ja).map(|p| p.session_id);
    let mut out = Vec::new();
    for p in &seznam {
        if p.pid <= 4
            || p.pid == ja
            || p.protection != core_types::proc::Protection::User
            || relace.is_some_and(|s| s != p.session_id)
            || NE.iter().any(|n| p.name.eq_ignore_ascii_case(n))
        {
            continue;
        }
        let exe = win_sys::procinfo::image_path(p.pid);
        let mut nalez = sedi(&r, exe.as_deref(), None);
        if nalez.is_none() {
            let cmd = win_sys::procinfo::command_line(p.pid);
            nalez = sedi(&r, None, cmd.as_deref());
        }
        if let Some((why, detail)) = nalez {
            out.push(ProcesProjektu {
                pid: p.pid,
                name: p.name.clone(),
                identity_key: p.identity_key.clone(),
                app_name: p.app_name.clone(),
                why,
                detail,
                cpu_pct: p.cpu_pct,
                ws_bytes: p.ws_bytes,
            });
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.pid.cmp(&b.pid)));
    Ok(out)
}

/// Programy, které z projektu právě běží. Na otevření projektu a na tlačítko.
#[tauri::command]
pub async fn query_dev_project_processes(id: String) -> Result<Vec<ProcesProjektu>, String> {
    crate::v_poolu(move || procesy_projektu(&id)).await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parovani_procesu_s_projektem() {
        let r = r"c:\users\x\projekty\app";
        // Exe v projektu (cargo run).
        assert_eq!(
            sedi(r, Some(r"C:\Users\X\Projekty\app\target\debug\app.exe"), None),
            Some(("exe", Some(r"target\debug\app.exe".into())))
        );
        // Node se skriptem z projektu (v uvozovkách i bez, lomítka).
        assert_eq!(sedi(r, Some(r"C:\Program Files\nodejs\node.exe"), None), None);
        assert_eq!(
            sedi(r, None, Some(r#""C:\Program Files\nodejs\node.exe" "C:\Users\X\Projekty\App\node_modules\vite\bin\vite.js" --port 5173"#)),
            Some(("cmd", Some(r"node_modules\vite\bin\vite.js".into())))
        );
        assert_eq!(
            sedi(r, None, Some("python C:/Users/X/Projekty/app/worker.py -v")),
            Some(("cmd", Some("worker.py".into())))
        );
        assert_eq!(
            sedi(r, None, Some(r"java -jar --dir=C:\Users\X\Projekty\app")),
            Some(("cmd", None))
        );
        // Sousední složka se stejným začátkem jména nepatří.
        assert_eq!(sedi(r, None, Some(r"node C:\Users\X\Projekty\app2\server.js")), None);
        assert_eq!(sedi(r, Some(r"C:\Users\X\Projekty\app2\x.exe"), None), None);
        // Pomocné procesy Electronu ne.
        assert_eq!(
            sedi(r, None, Some(r#"x.exe --type=renderer "C:\Users\X\Projekty\app""#)),
            None
        );
        assert_eq!(sedi("c:", None, Some("c:\\x")), None);
        // Vlastní skript s --type= ano (není to pomocník Chromia).
        assert_eq!(
            sedi(r, None, Some(r"node C:\Users\X\Projekty\app\cli.js --type=prod")),
            Some(("cmd", Some("cli.js".into())))
        );
        // `..` z projektu ven nepatří; dovnitř zpátky ano.
        assert_eq!(sedi(r, None, Some(r"node C:\Users\X\Projekty\app\..\shared\tool.js")), None);
        assert_eq!(
            sedi(r, None, Some(r"node C:\Users\X\Projekty\app\a\..\b.js")),
            Some(("cmd", Some("b.js".into())))
        );
        // Znaky, jejichž malé písmeno má jinou délku (İ, Ⱥ): kořen
        // i řádka se skládají stejně, detail se bere po znacích.
        let tr = r"C:\Users\İrem\Ⱥpp";
        assert_eq!(
            sedi(tr, None, Some(r"node C:\Users\İrem\Ⱥpp\server.js")),
            Some(("cmd", Some("server.js".into())))
        );
        assert_eq!(
            sedi(tr, Some(r"C:\Users\İrem\Ⱥpp\target\x.exe"), None),
            Some(("exe", Some(r"target\x.exe".into())))
        );
        // Kořen s koncovým lomítkem a \\?\ v image.
        assert_eq!(
            sedi(r"C:\Users\X\Projekty\app\", Some(r"\\?\C:\Users\X\Projekty\app\x.exe"), None),
            Some(("exe", Some("x.exe".into())))
        );
    }
}
