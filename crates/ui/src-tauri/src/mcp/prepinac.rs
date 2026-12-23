//! Přepínač „Číst stav počítače v Claudovi“. Výchozí je vypnuto.
//!
//! Zapnuto = existuje soubor. Mění ho jen Nastavení; můstek se na něj
//! ptá při každém dotazu, takže vypnutí platí hned. Druhý soubor stejně
//! říká, že uživatel vypnul ochranu osobních údajů.

use std::path::PathBuf;

const ZAPNUTO: &str = "mcp-zapnuto";
const BEZ_OCHRANY: &str = "mcp-bez-ochrany";

fn soubor(jmeno: &str) -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Winsent").join(jmeno))
}

fn je(jmeno: &str) -> bool {
    soubor(jmeno).is_some_and(|p| p.is_file())
}

pub fn zapnuto() -> bool {
    je(ZAPNUTO)
}

pub fn bez_ochrany() -> bool {
    je(BEZ_OCHRANY)
}

fn nastav(jmeno: &str, ano: bool) -> Result<(), String> {
    let p = soubor(jmeno).ok_or("chybí složka APPDATA")?;
    let r = if ano {
        p.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&p, ""))
    } else {
        match std::fs::remove_file(&p) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            r => r,
        }
    };
    r.map_err(|e| format!("Přepnutí se nepodařilo uložit: {e}"))
}

#[derive(serde::Serialize)]
pub struct McpStav {
    enabled: bool,
    unprotected: bool,
}

#[tauri::command(async)]
pub fn query_mcp() -> McpStav {
    McpStav { enabled: zapnuto(), unprotected: bez_ochrany() }
}

/// Vrací skutečný stav po přepnutí. Každé zapnutí začíná s ochranou.
#[tauri::command(async)]
pub fn set_mcp(enabled: bool) -> Result<McpStav, String> {
    nastav(BEZ_OCHRANY, false)?;
    nastav(ZAPNUTO, enabled)?;
    Ok(query_mcp())
}

#[tauri::command(async)]
pub fn set_mcp_unprotected(unprotected: bool) -> Result<McpStav, String> {
    nastav(BEZ_OCHRANY, unprotected && zapnuto())?;
    Ok(query_mcp())
}

/// Text k vložení Claudovi: co a kam přidat.
#[tauri::command(async)]
pub fn mcp_pokyn() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok(pokyn(&exe.display().to_string()))
}

fn pokyn(exe: &str) -> String {
    let konfig = serde_json::json!({
        "mcpServers": { "winsent": { "command": exe, "args": [super::PREPINAC] } }
    });
    format!(
        "Připoj mi Winsent jako MCP server pro všechny projekty (jen čte stav tohohle počítače a běží jen na vyžádání).\n\n\
         Claude Code:\nclaude mcp add --scope user winsent -- \"{exe}\" {}\n\n\
         Aplikace Claude, soubor claude_desktop_config.json (ostatní nastavení v něm nech). Novější verze ho mají \
         v %LOCALAPPDATA%\\Claude-Data\\claude_…\\, starší v %APPDATA%\\Claude\\; uprav ten, který existuje:\n{}\n",
        super::PREPINAC,
        serde_json::to_string_pretty(&konfig).unwrap_or_default()
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn pokyn_ma_prikaz_i_platny_json() {
        let t = super::pokyn(r"C:\Program Files\Winsent\syswatch-ui.exe");
        assert!(t.contains(r#"winsent -- "C:\Program Files\Winsent\syswatch-ui.exe" --mcp"#));
        assert!(t.contains(r"%LOCALAPPDATA%\Claude-Data\claude_…\, starší v %APPDATA%\Claude\;"));
        let j: serde_json::Value = serde_json::from_str(&t[t.find("{\n").unwrap()..]).unwrap();
        assert_eq!(j["mcpServers"]["winsent"]["command"], r"C:\Program Files\Winsent\syswatch-ui.exe");
        assert_eq!(j["mcpServers"]["winsent"]["args"][0], "--mcp");
    }
}
