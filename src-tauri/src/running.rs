//! Jeux en cours. Steam écrit le jeu lancé dans le registre (RunningAppID) : une lecture directe
//! toutes les 5 s coûte quelques microsecondes, sans lancer aucun programme externe.

use crate::state::AppState;
use std::time::Duration;
use tauri::{Emitter, Manager};

const POLL: Duration = Duration::from_secs(5);

pub fn spawn_watcher(app: tauri::AppHandle) {
    std::thread::Builder::new()
        .name("jeux-en-cours".into())
        .spawn(move || loop {
            let id = crate::steam::running_app_id();
            let now = if id == 0 { Vec::new() } else { vec![id.to_string()] };
            let st = app.state::<AppState>();
            if st.set_running(now.clone()) {
                // Une partie vient de finir : la bibliothèque relit le nouveau temps de jeu
                let _ = app.emit("running-changed", &now);
                if now.is_empty() {
                    let _ = app.emit("library-changed", ());
                }
            }
            std::thread::sleep(POLL);
        })
        .expect("démarrage de la surveillance des jeux");
}
