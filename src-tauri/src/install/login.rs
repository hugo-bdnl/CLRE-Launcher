//! Fenêtre de connexion GOG / Epic : la page officielle s'ouvre dans une fenêtre du launcher,
//! en navigation privée (rien n'est gardé). Le launcher ne voit jamais le mot de passe : il récupère
//! seulement le code de connexion que la plateforme renvoie à la fin.

use std::sync::mpsc;
use tauri::{AppHandle, Manager, Url, WebviewUrl, WebviewWindowBuilder};

/// Adresse fictive vers laquelle le script de la fenêtre renvoie le code Epic (jamais chargée).
pub const CODE_SINK: &str = "https://clre-login.invalid/code";

/// Ouvre `url` et attend qu'une navigation donne un code (`extract`). Erreur si la fenêtre est fermée.
pub fn wait_for_code(
    app: &AppHandle,
    label: &str,
    title: &str,
    url: &str,
    script: Option<&str>,
    extract: fn(&Url) -> Option<String>,
) -> Result<String, String> {
    if let Some(old) = app.get_webview_window(label) {
        let _ = old.destroy();
    }
    let (tx, rx) = mpsc::channel::<Result<String, String>>();
    let start = Url::parse(url).map_err(|e| e.to_string())?;
    let (nav_tx, handle, nav_label) = (tx.clone(), app.clone(), label.to_string());
    let mut builder = WebviewWindowBuilder::new(app, label, WebviewUrl::External(start))
        .title(title)
        .inner_size(520.0, 740.0)
        .center()
        .incognito(true)
        .on_navigation(move |u| {
            let Some(code) = extract(u) else {
                return u.scheme() == "https";
            };
            let _ = nav_tx.send(Ok(code));
            // Fermeture hors du rappel de navigation
            let (h, l) = (handle.clone(), nav_label.clone());
            std::thread::spawn(move || {
                if let Some(w) = h.get_webview_window(&l) {
                    let _ = w.destroy();
                }
            });
            false
        });
    if let Some(js) = script {
        builder = builder.initialization_script(js);
    }
    let window = builder
        .build()
        .map_err(|e| format!("Fenêtre de connexion impossible : {e}"))?;
    window.on_window_event(move |e| {
        if matches!(e, tauri::WindowEvent::Destroyed) {
            let _ = tx.send(Err("Connexion annulée".into()));
        }
    });
    rx.recv()
        .unwrap_or_else(|_| Err("Connexion annulée".into()))
}

/// Code dans le paramètre `name` d'une adresse qui commence par `prefix`.
pub fn query_code(u: &Url, prefix: &str, name: &str) -> Option<String> {
    u.as_str()
        .starts_with(prefix)
        .then(|| {
            u.query_pairs()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.into_owned())
        })
        .flatten()
        .filter(|c| !c.is_empty())
}
