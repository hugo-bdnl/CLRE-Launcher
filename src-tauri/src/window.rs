//! Fenêtre principale : créée à l'ouverture, détruite à la fermeture (pas seulement cachée).

use crate::state::{self, AppState};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

pub const MAIN: &str = "main";

pub fn show_main(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window(MAIN) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    if let Err(e) = create(app) {
        eprintln!("Ouverture de la fenêtre impossible : {e}");
    }
}

fn create(app: &tauri::AppHandle) -> tauri::Result<()> {
    let st = app.state::<AppState>();
    let assets = |p: &str| state::asset(app, p);
    let theme = st.themes.active(&st.prefs.get("appearance"), &assets);
    // Le thème est connu avant le premier affichage : pas d'appel synchrone ni de clignement
    // --self-test (versions de développement) : la page parcourt toutes ses vues et note les erreurs
    let self_test = cfg!(debug_assertions) && std::env::args().any(|a| a == "--self-test");
    let boot = format!(
        "window.__CLRE_BOOT__ = {};",
        serde_json::json!({ "theme": theme, "selfTest": self_test })
    );
    let close_to_tray = crate::prefs::system(&st.prefs.read())["closeToTray"]
        .as_bool()
        .unwrap_or(true);
    let window = WebviewWindowBuilder::new(app, MAIN, WebviewUrl::App("index.html".into()))
        .title("CLRE-Launcher")
        .inner_size(1440.0, 900.0)
        .min_inner_size(960.0, 640.0)
        .center()
        .background_color(tauri::window::Color(17, 17, 19, 255))
        .initialization_script(&boot)
        .build()?;
    let handle = app.clone();
    window.on_window_event(move |e| {
        // Sans « garder dans la barre des tâches », fermer la fenêtre quitte l'appli
        if matches!(e, tauri::WindowEvent::Destroyed) && !close_to_tray {
            handle.exit(0);
        }
    });
    Ok(())
}
