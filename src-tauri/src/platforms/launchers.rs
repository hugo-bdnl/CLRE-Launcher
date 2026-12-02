//! GOG Galaxy, Ubisoft Connect, EA app, Battle.net, Amazon Games et Riot : ce que leurs clients
//! écrivent dans le registre ou dans ProgramData. Aucun compte requis, aucun programme lancé.

use super::registry::{self, Values};
use crate::game::Game;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

fn program_data() -> PathBuf {
    std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
}

fn get<'a>(v: &'a Values, key: &str) -> Option<&'a str> {
    v.get(key).map(String::as_str).filter(|s| !s.is_empty())
}

// ---------- GOG Galaxy ----------
pub fn gog() -> Vec<Game> {
    let mut seen = HashSet::new();
    registry::subkeys("HKLM", r"SOFTWARE\WOW6432Node\GOG.com\Games")
        .into_iter()
        .filter_map(|(_, v)| {
            let (id, name) = (get(&v, "gameID")?, get(&v, "gameName")?);
            if get(&v, "dependsOn").is_some() {
                return None; // DLC
            }
            let dir = get(&v, "path").map(PathBuf::from);
            if !seen.insert(dir.clone()) {
                return None;
            }
            let mut g = Game::new("gog", id, name).with_dir(dir.clone());
            if let Some(exe) = get(&v, "exe").or_else(|| get(&v, "launchCommand")) {
                g = g.with_exe(PathBuf::from(exe));
            }
            g.working_dir = get(&v, "workingDir").map(PathBuf::from).or(dir);
            g.args = get(&v, "launchParam").map(String::from);
            Some(g)
        })
        .collect()
}

// ---------- Ubisoft Connect ----------
pub fn ubisoft() -> Vec<Game> {
    registry::subkeys("HKLM", r"SOFTWARE\WOW6432Node\Ubisoft\Launcher\Installs")
        .into_iter()
        .filter(|(id, _)| id.chars().all(|c| c.is_ascii_digit()))
        .filter_map(|(id, v)| {
            let dir = PathBuf::from(get(&v, "InstallDir")?.trim_end_matches(['\\', '/']));
            let name = dir.file_name()?.to_string_lossy().to_string();
            Some(Game::new("ubisoft", id, name).with_dir(Some(dir)))
        })
        .collect()
}

// ---------- EA app ----------
/// EA ne dit pas où le jeu est installé : l'EA app le lance ou propose de l'installer.
pub fn ea() -> Vec<Game> {
    let root = program_data().join(r"EA Desktop\InstallData");
    let Ok(dirs) = std::fs::read_dir(&root) else {
        return Vec::new();
    };
    dirs.flatten()
        .filter(|d| d.path().is_dir())
        .filter_map(|d| {
            let offer = std::fs::read_dir(d.path()).ok()?.flatten().find_map(|f| {
                f.file_name()
                    .to_string_lossy()
                    .strip_prefix("base-")
                    .map(String::from)
            })?;
            let mut g = Game::new("ea", offer, split_camel(&d.file_name().to_string_lossy()));
            g.managed = true;
            Some(g)
        })
        .collect()
}

/// « ItTakesTwo » → « It Takes Two »
fn split_camel(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    let mut prev_lower = false;
    for c in s.chars() {
        if c.is_uppercase() && prev_lower {
            out.push(' ');
        }
        prev_lower = c.is_lowercase();
        out.push(c);
    }
    out
}

// ---------- Battle.net ----------
const BNET_CODES: [(&str, &str); 23] = [
    ("wow", "WoW"),
    ("wow_classic", "WoWC"),
    ("pro", "Pro"),
    ("fenris", "Fen"),
    ("osi", "OSI"),
    ("hs_beta", "WTCG"),
    ("s2", "S2"),
    ("s1", "S1"),
    ("heroes", "Hero"),
    ("d3", "D3"),
    ("odin", "ODIN"),
    ("w3", "W3"),
    ("wlby", "WLBY"),
    ("zeus", "ZEUS"),
    ("viper", "VIPR"),
    ("lazarus", "LAZR"),
    ("fore", "FORE"),
    ("auks", "AUKS"),
    ("rtro", "RTRO"),
    ("anbs", "ANBS"),
    ("gryphon", "GRY"),
    ("spot", "SPOT"),
    ("aqua", "AQUA"),
];

fn arg_after<'a>(s: &'a str, flag: &str) -> Option<&'a str> {
    let rest = &s[s.find(flag)? + flag.len()..];
    let end = rest
        .find(|c: char| c.is_whitespace() || c == '"')
        .unwrap_or(rest.len());
    Some(&rest[..end]).filter(|x| !x.is_empty())
}

pub fn battlenet(entries: &[Values]) -> Vec<Game> {
    let uninstall = |e: &Values| get(e, "UninstallString").unwrap_or("").to_string();
    let is_client = |e: &Values| uninstall(e).to_lowercase().contains("--uid=battle.net");
    let client = entries
        .iter()
        .find(|e| is_client(e))
        .and_then(|e| get(e, "InstallLocation"))
        .map(|d| Path::new(d).join("Battle.net.exe"))
        .filter(|p| p.exists());
    entries
        .iter()
        .filter(|e| uninstall(e).contains("Blizzard Uninstaller") && !is_client(e))
        .filter_map(|e| {
            let name = get(e, "DisplayName")?;
            let cmd = uninstall(e);
            let uid = arg_after(&cmd, "--uid=")
                .map(str::to_lowercase)
                .unwrap_or_else(|| name.to_string());
            let base = uid.split('_').next().unwrap_or("");
            let code = BNET_CODES
                .iter()
                .find(|(k, _)| *k == uid || *k == base)
                .map(|(_, c)| c.to_string());
            let mut g = Game::new("battlenet", uid.clone(), name)
                .with_dir(get(e, "InstallLocation").map(PathBuf::from));
            g.bnet_code = code;
            g.bnet_exe = client.clone();
            Some(g)
        })
        .collect()
}

// ---------- Amazon Games ----------
pub fn amazon(entries: &[Values]) -> Vec<Game> {
    entries
        .iter()
        .filter(|e| get(e, "UninstallString").is_some_and(|u| u.contains("Amazon Game Remover")))
        .filter_map(|e| {
            let name = get(e, "DisplayName")?;
            let id = get(e, "UninstallString")
                .and_then(|u| arg_after(u, "-p "))
                .unwrap_or(name);
            Some(
                Game::new("amazon", id, name)
                    .with_dir(get(e, "InstallLocation").map(PathBuf::from)),
            )
        })
        .collect()
}

// ---------- Riot ----------
const RIOT: [(&str, &str, &[&str]); 4] = [
    (
        "league_of_legends",
        "League of Legends",
        &["leagueclient.exe", "league of legends.exe"],
    ),
    (
        "valorant",
        "VALORANT",
        &["valorant-win64-shipping.exe", "valorant.exe"],
    ),
    ("bacon", "Legends of Runeterra", &["lor.exe"]),
    ("lion", "2XKO", &["2xko.exe", "2xko-win64-shipping.exe"]),
];

pub fn riot() -> Vec<Game> {
    let base = program_data().join("Riot Games");
    let installs: serde_json::Value = std::fs::read(base.join("RiotClientInstalls.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let client = ["rc_default", "rc_live"]
        .iter()
        .filter_map(|k| installs[*k].as_str())
        .map(PathBuf::from)
        .chain([PathBuf::from(
            r"C:\Riot Games\Riot Client\RiotClientServices.exe",
        )])
        .find(|p| p.exists());
    RIOT.iter()
        .filter_map(|(id, name, procs)| {
            let yaml = base
                .join("Metadata")
                .join(format!("{id}.live"))
                .join(format!("{id}.live.product_settings.yaml"));
            let text = std::fs::read_to_string(yaml).ok()?; // absent : pas installé
            let dir = text
                .lines()
                .find_map(|l| l.trim().strip_prefix("product_install_full_path:"))
                .map(|v| PathBuf::from(v.trim().trim_matches('"').replace('/', "\\")));
            let mut g = Game::new("riot", *id, *name).with_dir(dir);
            // Le dossier peut rester après une désinstallation : il faut aussi le client Riot
            g.installed = g.installed && client.is_some();
            g.riot_client = client.clone();
            g.process_names = procs.iter().map(|p| p.to_string()).collect();
            Some(g)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separe_les_mots_colles() {
        assert_eq!(split_camel("ItTakesTwo"), "It Takes Two");
    }

    #[test]
    fn lit_un_argument_de_ligne_de_commande() {
        let cmd = r#""C:\Battle.net\Blizzard Uninstaller.exe" --lang=frFR --uid=wow_classic --displayname="WoW""#;
        assert_eq!(arg_after(cmd, "--uid="), Some("wow_classic"));
    }
}
