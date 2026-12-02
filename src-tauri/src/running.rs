//! Jeux en cours, relevés toutes les 5 s :
//! - Steam écrit le jeu lancé dans le registre (RunningAppID) : lecture directe, quelques µs ;
//! - les autres plateformes : liste des processus via l'API Windows, seulement s'il y a des jeux
//!   à surveiller.
//! Chaque relevé alimente les sessions (temps de jeu hors Steam).

use crate::state::AppState;
use std::time::Duration;
use tauri::{Emitter, Manager};

const POLL: Duration = Duration::from_secs(5);

pub fn spawn_watcher(app: tauri::AppHandle) {
    std::thread::Builder::new()
        .name("jeux-en-cours".into())
        .spawn(move || loop {
            tick(&app);
            std::thread::sleep(POLL);
        })
        .expect("démarrage de la surveillance des jeux");
}

fn tick(app: &tauri::AppHandle) {
    let st = app.state::<AppState>();
    let mut now = Vec::new();
    let steam_id = crate::steam::running_app_id();
    if steam_id != 0 {
        now.push(steam_id.to_string());
    }
    let watched = st.watched();
    if !watched.is_empty() {
        let procs = crate::processes::running_names();
        now.extend(
            watched
                .into_iter()
                .filter(|(_, _, names)| names.iter().any(|n| procs.contains(n)))
                .map(|(key, _, _)| key),
        );
    }
    now.sort();

    let named: Vec<(String, String)> = now.iter().map(|k| (k.clone(), st.name_of(k))).collect();
    if let Ok(mut sessions) = st.sessions.lock() {
        sessions.tick(&named);
    }
    if let Some(previous) = st.set_running(now.clone()) {
        let _ = app.emit("running-changed", &now);
        // Une partie hors Steam vient de finir : la bibliothèque relit le nouveau temps de jeu
        if previous.iter().any(|k| !now.contains(k)) {
            let _ = app.emit("library-changed", ());
        }
    }
}
