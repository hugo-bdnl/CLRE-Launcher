//! État partagé du cœur : préférences, thèmes, sessions de jeu, dernière bibliothèque connue.

use crate::game::Game;
use crate::install::{epic::Epic, gog::Gog};
use crate::prefs::{self, Prefs};
use crate::sessions::Sessions;
use crate::themes::Themes;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

pub struct AppState {
    pub data_dir: PathBuf,
    pub prefs: Prefs,
    pub themes: Themes,
    pub sessions: Mutex<Sessions>,
    pub gog: Gog,
    pub epic: Epic,
    steam_path: Mutex<Option<PathBuf>>,
    games: Mutex<HashMap<String, Game>>,
    running: Mutex<Vec<String>>,
    /// Compte Steam affiché : (numéro de compte court, SteamID64)
    steam_user: Mutex<Option<(String, String)>>,
    /// Une recherche de visuels en ligne à la fois
    pub art_busy: Mutex<bool>,
}

impl AppState {
    pub fn new() -> Self {
        let dir = prefs::data_dir();
        Self {
            prefs: Prefs::load(&dir),
            themes: Themes::new(&dir),
            sessions: Mutex::new(Sessions::load(&dir)),
            gog: Gog::new(&dir),
            epic: Epic::new(&dir),
            data_dir: dir,
            steam_path: Mutex::new(None),
            games: Mutex::new(HashMap::new()),
            running: Mutex::new(Vec::new()),
            steam_user: Mutex::new(None),
            art_busy: Mutex::new(false),
        }
    }

    /// Dossier de Steam, cherché une fois puis gardé tant qu'il existe.
    pub fn steam_path(&self) -> Option<PathBuf> {
        let mut cached = self.steam_path.lock().ok()?;
        if cached
            .as_ref()
            .is_none_or(|p| !p.join("steamapps").is_dir())
        {
            *cached = crate::steam::find_steam_path();
        }
        cached.clone()
    }

    pub fn set_games(&self, games: &[Game]) {
        if let Ok(mut g) = self.games.lock() {
            *g = games.iter().map(|x| (x.key.clone(), x.clone())).collect();
        }
    }

    pub fn games(&self) -> Vec<Game> {
        self.games
            .lock()
            .map(|g| g.values().cloned().collect())
            .unwrap_or_default()
    }

    pub fn set_steam_user(&self, account_id: &str, id64: &str) {
        if let Ok(mut u) = self.steam_user.lock() {
            *u = Some((account_id.to_string(), id64.to_string()));
        }
    }

    pub fn steam_account(&self) -> Option<String> {
        self.steam_user.lock().ok()?.as_ref().map(|u| u.0.clone())
    }

    pub fn steam_id64(&self) -> Option<String> {
        self.steam_user.lock().ok()?.as_ref().map(|u| u.1.clone())
    }

    pub fn game(&self, key: &str) -> Option<Game> {
        self.games.lock().ok()?.get(key).cloned()
    }

    /// Jeux hors Steam installés dont on connaît les exécutables : (clé, nom, exécutables).
    pub fn watched(&self) -> Vec<(String, String, Vec<String>)> {
        let Ok(games) = self.games.lock() else {
            return Vec::new();
        };
        games
            .values()
            .filter(|g| g.store != "steam" && g.installed && !g.process_names.is_empty())
            .map(|g| (g.key.clone(), g.name.clone(), g.process_names.clone()))
            .collect()
    }

    pub fn name_of(&self, key: &str) -> String {
        self.games
            .lock()
            .ok()
            .and_then(|g| g.get(key).map(|x| x.name.clone()))
            .unwrap_or_else(|| key.to_string())
    }

    pub fn running(&self) -> Vec<String> {
        self.running.lock().map(|r| r.clone()).unwrap_or_default()
    }

    /// Remplace la liste des jeux en cours ; renvoie l'ancienne si elle a changé.
    pub fn set_running(&self, now: Vec<String>) -> Option<Vec<String>> {
        let mut r = self.running.lock().ok()?;
        if *r == now {
            return None;
        }
        Some(std::mem::replace(&mut *r, now))
    }
}

/// Fichier embarqué de l'interface (thèmes intégrés).
pub fn asset(app: &tauri::AppHandle, path: &str) -> Option<Vec<u8>> {
    app.asset_resolver()
        .get(path.to_string())
        .map(|a| a.bytes().to_vec())
}
