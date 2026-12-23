//! Přepínač „Číst stav počítače v Claudovi“. Výchozí je vypnuto.
//!
//! Zapnuto = existuje soubor. Mění ho jen Nastavení; můstek se na něj
//! ptá při každém dotazu, takže vypnutí platí hned.

use std::path::PathBuf;

fn soubor() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(r"Winsent\mcp-zapnuto"))
}

pub fn zapnuto() -> bool {
    soubor().is_some_and(|p| p.is_file())
}

fn nastav(ano: bool) -> Result<(), String> {
    let p = soubor().ok_or("chybí složka APPDATA")?;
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

#[tauri::command(async)]
pub fn query_mcp() -> bool {
    zapnuto()
}

/// Vrací skutečný stav po přepnutí.
#[tauri::command(async)]
pub fn set_mcp(enabled: bool) -> Result<bool, String> {
    nastav(enabled)?;
    Ok(zapnuto())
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
         Aplikace Claude, soubor %APPDATA%\\Claude\\claude_desktop_config.json (ostatní nastavení v něm nech):\n{}\n",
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
        let j: serde_json::Value = serde_json::from_str(&t[t.find("{\n").unwrap()..]).unwrap();
        assert_eq!(j["mcpServers"]["winsent"]["command"], r"C:\Program Files\Winsent\syswatch-ui.exe");
        assert_eq!(j["mcpServers"]["winsent"]["args"][0], "--mcp");
    }
}
