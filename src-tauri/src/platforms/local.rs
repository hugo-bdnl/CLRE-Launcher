//! Jeux installés avec l'app itch.io, et jeux ajoutés à la main dans le launcher.

use crate::game::Game;
use flate2::read::GzDecoder;
use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Exécutables à ne jamais prendre pour le jeu
const NOT_THE_GAME: [&str; 7] = [
    "unins",
    "crash",
    "setup",
    "redist",
    "vc_",
    "dxsetup",
    "ue4prereq",
];

// ---------- itch.io ----------
pub fn itch() -> Vec<Game> {
    let apps = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join(r"itch\apps");
    let Ok(dirs) = std::fs::read_dir(&apps) else {
        return Vec::new();
    };
    dirs.flatten()
        .filter(|d| d.path().is_dir())
        .filter_map(|d| {
            let dir = d.path();
            let receipt = read_receipt(&dir.join(".itch").join("receipt.json.gz"))?;
            let game = &receipt["game"];
            let folder = d.file_name().to_string_lossy().to_string();
            let id = game["id"]
                .as_i64()
                .map(|i| i.to_string())
                .unwrap_or_else(|| folder.clone());
            let mut g = Game::new("itch", id, game["title"].as_str().unwrap_or(&folder));
            g.installed = true;
            g.install_dir = Some(dir.clone());
            g.library = Some(apps.clone());
            if let Some(exe) = find_exe(&dir, 0) {
                g.working_dir = exe.parent().map(PathBuf::from);
                g = g.with_exe(exe);
            }
            g.custom_cover = game["stillCoverUrl"]
                .as_str()
                .or_else(|| game["coverUrl"].as_str())
                .filter(|u| u.starts_with("https://"))
                .map(String::from);
            Some(g)
        })
        .collect()
}

fn read_receipt(path: &Path) -> Option<Value> {
    let mut text = String::new();
    GzDecoder::new(std::fs::File::open(path).ok()?)
        .take(4 * 1024 * 1024)
        .read_to_string(&mut text)
        .ok()?;
    serde_json::from_str(&text).ok()
}

/// Premier exécutable plausible du dossier (2 niveaux de sous-dossiers au plus).
fn find_exe(dir: &Path, depth: u8) -> Option<PathBuf> {
    let entries: Vec<_> = std::fs::read_dir(dir).ok()?.flatten().collect();
    let plausible = |p: &Path| {
        let n = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_lowercase();
        n.ends_with(".exe") && !NOT_THE_GAME.iter().any(|bad| n.contains(bad))
    };
    entries
        .iter()
        .map(|e| e.path())
        .find(|p| p.is_file() && plausible(p))
        .or_else(|| {
            (depth < 2)
                .then(|| {
                    entries
                        .iter()
                        .map(|e| e.path())
                        .filter(|p| p.is_dir() && !p.ends_with(".itch"))
                        .find_map(|p| find_exe(&p, depth + 1))
                })
                .flatten()
        })
}

// ---------- Jeux ajoutés à la main (prefs.customGames) ----------
pub fn custom(list: &Value) -> Vec<Game> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let (id, exe) = (c["id"].as_str()?, PathBuf::from(c["exe"].as_str()?));
            let mut g = Game::new("custom", id, c["name"].as_str().unwrap_or(id));
            let dir = exe.parent().map(PathBuf::from);
            g.installed = exe.exists();
            g.library = dir.as_ref().and_then(|d| d.parent()).map(PathBuf::from);
            g.install_dir = dir.clone();
            g.working_dir = dir;
            g.args = c["args"]
                .as_str()
                .filter(|a| !a.is_empty())
                .map(String::from);
            g.custom_cover = c["cover"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(crate::steam::art::from_legacy);
            Some(g.with_exe(exe))
        })
        .collect()
}
