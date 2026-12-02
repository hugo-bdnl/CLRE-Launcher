//! Epic Games, lu dans les fichiers locaux du Epic Games Launcher :
//! - jeux installés : ProgramData\Epic\EpicGamesLauncher\Data\Manifests\*.item (JSON)
//! - jeux possédés et visuels : Data\Catalog\catcache.bin (JSON encodé en base64)
//! Epic ne garde pas le temps de jeu sur le PC : le launcher le mesure lui-même (sessions).

use crate::game::{Art, Game};
use base64::Engine;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

const BAD_CATEGORIES: [&str; 13] = [
    "addons",
    "testing",
    "hidden",
    "engines",
    "software",
    "assets",
    "plugins",
    "projects",
    "bundles",
    "points",
    "subscription",
    "developer",
    "audience",
];

pub fn data_dir() -> PathBuf {
    std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
        .join(r"Epic\EpicGamesLauncher\Data")
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn catalog(dir: &Path) -> Vec<Value> {
    let Ok(raw) = std::fs::read(dir.join("Catalog").join("catcache.bin")) else {
        return Vec::new();
    };
    let raw: Vec<u8> = raw
        .into_iter()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    base64::engine::general_purpose::STANDARD
        .decode(raw)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
}

fn installed_manifests(dir: &Path) -> HashMap<String, Value> {
    let Ok(entries) = std::fs::read_dir(dir.join("Manifests")) else {
        return HashMap::new();
    };
    entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "item"))
        .filter_map(|e| read_json(&e.path()))
        .filter(|m| {
            let main = m["MainGameAppName"].as_str().unwrap_or("");
            let is_game = m["AppCategories"]
                .as_array()
                .is_some_and(|c| c.iter().any(|x| x == "games"));
            m["bIsIncompleteInstall"] != true
                && (main.is_empty() || main == m["AppName"].as_str().unwrap_or(""))
                && is_game
        })
        .filter_map(|m| Some((m["CatalogItemId"].as_str()?.to_string(), m)))
        .collect()
}

pub fn load() -> Vec<Game> {
    let dir = data_dir();
    if !dir.is_dir() {
        return Vec::new();
    }
    let installed = installed_manifests(&dir);
    let mut games: BTreeMap<String, Game> = BTreeMap::new();
    for item in catalog(&dir) {
        let cats: Vec<&str> = item["categories"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c["path"].as_str())
            .collect();
        if !cats.contains(&"games")
            || cats
                .iter()
                .any(|c| BAD_CATEGORIES.iter().any(|b| c.starts_with(b)))
        {
            continue;
        }
        if item["mainGameItem"]["id"]
            .as_str()
            .is_some_and(|id| !id.is_empty())
        {
            continue; // DLC
        }
        let release = item["releaseInfo"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|r| {
                r["platform"].as_array().is_some_and(|p| {
                    p.iter().any(|x| {
                        x.as_str()
                            .is_some_and(|s| s.to_lowercase().starts_with("win"))
                    })
                })
            });
        let (Some(id), Some(release)) = (item["id"].as_str(), release) else {
            continue;
        };
        let manifest = installed.get(id);
        let app_name = manifest
            .and_then(|m| m["AppName"].as_str())
            .or_else(|| release["appId"].as_str())
            .unwrap_or(id)
            .to_string();
        games.insert(id.to_string(), make_game(&item, manifest, &app_name));
    }
    // Installés absents du cache du catalogue
    for (id, m) in &installed {
        if !games.contains_key(id) {
            let item = serde_json::json!({ "id": id, "namespace": m["CatalogNamespace"], "title": m["DisplayName"] });
            games.insert(
                id.clone(),
                make_game(&item, Some(m), m["AppName"].as_str().unwrap_or(id)),
            );
        }
    }
    // Plusieurs fiches du catalogue peuvent mener au même jeu (Fortnite) : une seule entrée par clé,
    // de préférence celle qui est installée
    let mut by_key: BTreeMap<String, Game> = BTreeMap::new();
    for g in games.into_values() {
        let keep_old = by_key
            .get(&g.key)
            .is_some_and(|old| old.installed || !g.installed);
        if !keep_old {
            by_key.insert(g.key.clone(), g);
        }
    }
    by_key.into_values().collect()
}

fn image(item: &Value, kinds: &[&str]) -> String {
    let imgs = item["keyImages"].as_array();
    kinds
        .iter()
        .find_map(|k| {
            imgs.into_iter()
                .flatten()
                .find(|i| i["type"] == *k)
                .and_then(|i| i["url"].as_str())
        })
        .unwrap_or("")
        .to_string()
}

pub fn make_game(item: &Value, manifest: Option<&Value>, app_name: &str) -> Game {
    let title = item["title"]
        .as_str()
        .or_else(|| manifest.and_then(|m| m["DisplayName"].as_str()))
        .unwrap_or(app_name);
    let mut g = Game::new("epic", app_name, clean_title(title));
    g.app_name = Some(app_name.to_string());
    g.namespace = item["namespace"]
        .as_str()
        .or_else(|| manifest.and_then(|m| m["CatalogNamespace"].as_str()))
        .map(String::from);
    g.catalog_item_id = item["id"].as_str().map(String::from);
    g.developer = item["developer"].as_str().unwrap_or("").to_string();
    let mut procs: Vec<String> = item["customAttributes"]["ProcessNames"]["value"]
        .as_str()
        .unwrap_or("")
        .split(',')
        .map(|p| p.trim().to_lowercase())
        .filter(|p| !p.is_empty())
        .collect();
    if let Some(m) = manifest {
        let dir = m["InstallLocation"].as_str().map(PathBuf::from);
        g = g.with_dir(dir);
        g.installed = true;
        g.size_on_disk = m["InstallSize"].as_i64().unwrap_or(0);
        if let Some(exe) = m["LaunchExecutable"]
            .as_str()
            .and_then(|e| Path::new(e).file_name())
            .and_then(|n| n.to_str())
        {
            procs.push(exe.to_lowercase());
        }
    }
    procs.sort();
    procs.dedup();
    g.process_names = procs;
    let cover = image(item, &["DieselGameBoxTall", "OfferImageTall", "Thumbnail"]);
    let wide = image(item, &["DieselGameBox", "OfferImageWide", "Featured"]);
    let or = |a: &str, b: &str| {
        if a.is_empty() {
            b.to_string()
        } else {
            a.to_string()
        }
    };
    g.art = Art {
        cover: or(&cover, &wide),
        hero: or(&wide, &cover),
        logo: image(item, &["DieselGameBoxLogo"]),
        header: or(&wide, &cover),
    };
    g
}

/// Le cache d'Epic enregistre les caractères non ASCII (™, ®, accents) comme « ? » :
/// on reconstruit au mieux, comme la version Electron.
pub fn clean_title(t: &str) -> String {
    let chars: Vec<char> = t.replace('\u{a0}', " ").chars().collect();
    let mut out = String::with_capacity(chars.len());
    for (i, &c) in chars.iter().enumerate() {
        if c != '?' {
            out.push(c);
            continue;
        }
        let prev = i.checked_sub(1).and_then(|j| chars.get(j)).copied();
        let next = chars.get(i + 1).copied();
        let after = chars.get(i + 2).copied();
        let is_letter = |c: Option<char>| c.is_some_and(char::is_alphabetic);
        match (prev, next) {
            (Some(p), Some(n)) if p.is_lowercase() && n.is_uppercase() => out.push(' '), // Monument?Valley
            (Some(p), Some(n)) if p.is_alphabetic() && n.is_numeric() => out.push(' '),  // PAYDAY?2
            (Some(p), Some('s')) if p.is_alphabetic() && !is_letter(after) => out.push('’'), // Director?s
            (Some(p), n)
                if p.is_alphanumeric()
                    && n.is_none_or(|n| n.is_whitespace() || ":,.)".contains(n)) => {} // ™ / ®
            (Some(' '), Some(' ')) => out.push('–'),
            (_, Some(n)) if n.is_lowercase() => out.push('é'), // D?tective, ?dition
            _ => out.push(c),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn uri(g: &Game, action: &str) -> String {
    let id = format!(
        "{}:{}:{}",
        g.namespace.as_deref().unwrap_or(""),
        g.catalog_item_id.as_deref().unwrap_or(""),
        g.app_name.as_deref().unwrap_or("")
    );
    format!(
        "com.epicgames.launcher://apps/{}?action={action}&silent=true",
        percent_encoding::utf8_percent_encode(&id, percent_encoding::NON_ALPHANUMERIC)
    )
}

#[cfg(test)]
mod tests {
    use super::clean_title;

    #[test]
    fn reconstruit_les_titres_abimes() {
        assert_eq!(clean_title("Monument?Valley"), "Monument Valley");
        assert_eq!(clean_title("PAYDAY?2"), "PAYDAY 2");
        assert_eq!(clean_title("Director?s Cut"), "Director’s Cut");
        assert_eq!(clean_title("LEGO? Star Wars"), "LEGO Star Wars");
        assert_eq!(clean_title("Firestone ? Idle"), "Firestone – Idle");
        assert_eq!(clean_title("D?tective ?dition"), "Détective édition");
    }
}
