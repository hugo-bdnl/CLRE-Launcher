//! État partagé du cœur : préférences, thèmes, dernière bibliothèque connue.

use crate::prefs::{self, Prefs};
use crate::themes::Themes;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

/// Ce que le cœur garde d'un jeu entre deux synchros (pour les actions sur une clé).
#[derive(Debug, Clone)]
pub struct GameRef {
    pub store: &'static str,
    pub appid: u32,
    pub install_dir: Option<PathBuf>,
}

pub struct AppState {
    pub prefs: Prefs,
    pub themes: Themes,
    steam_path: Mutex<Option<PathBuf>>,
    games: Mutex<HashMap<String, GameRef>>,
    running: Mutex<Vec<String>>,
}

impl AppState {
    pub fn new() -> Self {
        let dir = prefs::data_dir();
        Self {
            prefs: Prefs::load(&dir),
            themes: Themes::new(&dir),
            steam_path: Mutex::new(None),
            games: Mutex::new(HashMap::new()),
            running: Mutex::new(Vec::new()),
        }
    }

    /// Dossier de Steam, cherché une fois puis gardé tant qu'il existe.
    pub fn steam_path(&self) -> Option<PathBuf> {
        let mut cached = self.steam_path.lock().ok()?;
        if cached.as_ref().is_none_or(|p| !p.join("steamapps").is_dir()) {
            *cached = crate::steam::find_steam_path();
        }
        cached.clone()
    }

    pub fn set_games(&self, games: HashMap<String, GameRef>) {
        if let Ok(mut g) = self.games.lock() {
            *g = games;
        }
    }

    pub fn game(&self, key: &str) -> Option<GameRef> {
        self.games.lock().ok()?.get(key).cloned()
    }

    pub fn running(&self) -> Vec<String> {
        self.running.lock().map(|r| r.clone()).unwrap_or_default()
    }

    /// Remplace la liste des jeux en cours ; renvoie vrai si elle a changé.
    pub fn set_running(&self, now: Vec<String>) -> bool {
        let Ok(mut r) = self.running.lock() else { return false };
        if *r == now {
            return false;
        }
        *r = now;
        true
    }
}

/// Fichier embarqué de l'interface (thèmes intégrés).
pub fn asset(app: &tauri::AppHandle, path: &str) -> Option<Vec<u8>> {
    app.asset_resolver().get(path.to_string()).map(|a| a.bytes().to_vec())
}
