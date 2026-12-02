//! Pages secondaires : historique (sessions, journal, stockage, captures), fiche Steam (succès,
//! actualités, mods), fiche enrichie (magasin, config du PC, durée de vie, vitrine) et gestion
//! des jeux (jeux perso, options de lancement, jaquettes, raccourcis).

pub mod history;
pub mod hltb;
pub mod manage;
pub mod steam_extras;
pub mod store;
pub mod text;

use crate::game::Game;
use crate::state::AppState;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// GET qui renvoie le JSON d'une réponse 200, None sinon (hors ligne, erreur HTTP, JSON invalide).
pub fn get_json(url: &str) -> Option<Value> {
    get_json_status(url).ok()
}

/// GET JSON avec le code d'erreur en clair pour l'interface.
pub fn get_json_status(url: &str) -> Result<Value, String> {
    let mut r = crate::install::agent(20)
        .get(url)
        .call()
        .map_err(|_| "Connexion impossible : vérifie ta connexion internet".to_string())?;
    let status = r.status().as_u16();
    if status != 200 {
        return Err(format!("HTTP {status}"));
    }
    r.body_mut()
        .with_config()
        .limit(32 * 1024 * 1024)
        .read_json()
        .map_err(|e| format!("Réponse illisible : {e}"))
}

type Cache = Mutex<HashMap<String, (Instant, Value)>>;
fn cache() -> &'static Cache {
    static C: OnceLock<Cache> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// Résultat réseau gardé en mémoire `ttl` secondes (les erreurs ne sont pas gardées).
pub fn cached(
    key: &str,
    ttl: u64,
    f: impl FnOnce() -> Result<Value, String>,
) -> Result<Value, String> {
    if let Some((t, v)) = cache().lock().ok().and_then(|c| c.get(key).cloned()) {
        if t.elapsed() < Duration::from_secs(ttl) {
            return Ok(v);
        }
    }
    let v = f()?;
    if let Ok(mut c) = cache().lock() {
        c.insert(key.to_string(), (Instant::now(), v.clone()));
    }
    Ok(v)
}

/// Dossier de Steam et compte Steam affiché (numéro de compte court, celui des dossiers userdata).
pub fn steam_account(st: &AppState) -> Option<(PathBuf, String)> {
    Some((st.steam_path()?, st.steam_account()?))
}

/// Fiche Steam d'un jeu : le sien, ou celle du même jeu sur Steam pour les autres plateformes.
pub fn steam_app_id(g: &Game) -> Option<u32> {
    if g.store == "steam" {
        g.appid
    } else {
        g.steam_app_id
    }
}

/// Fichier JSON de cache dans le dossier de données (vide s'il est absent ou illisible).
pub fn read_json(st: &AppState, name: &str) -> Value {
    std::fs::read(st.data_dir.join(name))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| serde_json::json!({}))
}

pub fn write_json(st: &AppState, name: &str, v: &Value) {
    if let Err(e) = crate::prefs::write_atomic(&st.data_dir.join(name), v) {
        eprintln!("{name} : {e}");
    }
}
