//! Xbox / Game Pass PC : les paquets Windows qui contiennent un MicrosoftGame.config.
//! On lit le registre des paquets de l'utilisateur puis les fichiers de chaque jeu, au lieu du
//! PowerShell `Get-AppxPackage` de l'ancienne version (plusieurs secondes, ~100 Mo de RAM).

use super::registry;
use crate::game::Game;
use std::path::{Path, PathBuf};

const PACKAGES: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";

pub fn load() -> Vec<Game> {
    registry::subkeys("HKCU", PACKAGES)
        .into_iter()
        .filter_map(|(full_name, v)| {
            let root = PathBuf::from(v.get("PackageRootFolder")?);
            let config = std::fs::read_to_string(root.join("MicrosoftGame.config")).ok()?;
            game_from(&full_name, &root, &config)
        })
        .collect()
}

fn game_from(full_name: &str, root: &Path, config: &str) -> Option<Game> {
    let name = attr(config, "ShellVisuals", "DefaultDisplayName")
        .filter(|n| !n.starts_with("ms-resource:"))?;
    let pfn = family_name(full_name)?;
    let manifest = std::fs::read_to_string(root.join("AppxManifest.xml")).unwrap_or_default();
    let app_id = attr(&manifest, "Application", "Id")?;
    let mut g = Game::new("xbox", pfn.clone(), name).with_dir(Some(root.to_path_buf()));
    g.publisher = attr(config, "ShellVisuals", "PublisherDisplayName").unwrap_or_default();
    g.aumid = Some(format!("{pfn}!{app_id}"));
    g.store_id = element(config, "StoreId");
    if let Some(exe) = attr(config, "Executable", "Name") {
        if let Some(file) = Path::new(&exe).file_name().and_then(|f| f.to_str()) {
            g.process_names = vec![file.to_lowercase()];
        }
    }
    Some(g)
}

/// « Nom_Version_Archi_Ressource_Éditeur » → « Nom_Éditeur »
fn family_name(full_name: &str) -> Option<String> {
    let parts: Vec<&str> = full_name.split('_').collect();
    (parts.len() >= 5).then(|| format!("{}_{}", parts[0], parts[parts.len() - 1]))
}

/// Valeur de l'attribut `name` de la première balise `<tag …>`.
fn attr(xml: &str, tag: &str, name: &str) -> Option<String> {
    let start = xml
        .find(&format!("<{tag} "))
        .or_else(|| xml.find(&format!("<{tag}\n")))
        .or_else(|| xml.find(&format!("<{tag}\r")))?;
    let open = &xml[start..start + xml[start..].find('>')?];
    let key = format!(" {name}=\"");
    let pos = open.find(&key).or_else(|| {
        open.find(&format!("\n{name}=\""))
            .or_else(|| open.find(&format!("\t{name}=\"")))
    })?;
    let value_start = pos + key.len();
    let value = &open[value_start..value_start + open[value_start..].find('"')?];
    Some(unescape(value)).filter(|v| !v.is_empty())
}

/// Texte de la première balise `<tag>…</tag>`.
fn element(xml: &str, tag: &str) -> Option<String> {
    let start = xml.find(&format!("<{tag}>"))? + tag.len() + 2;
    let end = start + xml[start..].find(&format!("</{tag}>"))?;
    Some(unescape(xml[start..end].trim())).filter(|v| !v.is_empty())
}

fn unescape(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lit_le_microsoftgame_config() {
        let cfg = r#"<Game configVersion="1"><Identity Name="X" /><ExecutableList><Executable Name="Game\Forza.exe" Id="Game" /></ExecutableList>
            <ShellVisuals DefaultDisplayName="Forza Horizon 5" PublisherDisplayName="Xbox Game Studios &amp; co" /><StoreId>9NKX70BBCDRN</StoreId></Game>"#;
        assert_eq!(
            attr(cfg, "ShellVisuals", "DefaultDisplayName").as_deref(),
            Some("Forza Horizon 5")
        );
        assert_eq!(
            attr(cfg, "ShellVisuals", "PublisherDisplayName").as_deref(),
            Some("Xbox Game Studios & co")
        );
        assert_eq!(
            attr(cfg, "Executable", "Name").as_deref(),
            Some(r"Game\Forza.exe")
        );
        assert_eq!(element(cfg, "StoreId").as_deref(), Some("9NKX70BBCDRN"));
    }

    #[test]
    fn calcule_le_nom_de_famille_du_paquet() {
        assert_eq!(
            family_name("Microsoft.624F8B84B80_3.490.689.0_x64__8wekyb3d8bbwe").as_deref(),
            Some("Microsoft.624F8B84B80_8wekyb3d8bbwe")
        );
    }
}
