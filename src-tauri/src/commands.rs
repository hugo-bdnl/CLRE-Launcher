//! Commandes appelées par l'interface (window.launcher.* dans ui/bridge.js).
//! Tout ce qui vient de la page est validé ici : clés, adresses, réglages.

use crate::state::{self, AppState};
use crate::{launch, prefs, window};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, State};

type Res<T> = Result<T, String>;

#[tauri::command]
pub async fn library(app: AppHandle, fresh: Option<bool>) -> Res<Value> {
    let _ = fresh; // pas de cache réseau à vider tant que la Web API n'est pas portée
    tauri::async_runtime::spawn_blocking(move || crate::library::build(&app))
        .await
        .map_err(|e| e.to_string())?
}

/// Action sur un jeu. Les échecs reviennent sous la forme { error } (la page les affiche) ;
/// l'installation directe GOG / Epic peut aussi répondre { needLogin } ou { queued }.
#[tauri::command]
pub async fn game_action(
    app: AppHandle,
    key: String,
    kind: String,
    extra: Option<String>,
) -> Res<Value> {
    if !["play", "install", "uninstall", "store", "details"].contains(&kind.as_str()) {
        return Err("Action inconnue".into());
    }
    tauri::async_runtime::spawn_blocking(move || do_action(&app, &key, &kind, extra))
        .await
        .map_err(|e| e.to_string())
}

/// Action sur un jeu, depuis la page ou depuis un raccourci du Bureau (`--play=<clé>`).
pub fn do_action(app: &AppHandle, key: &str, kind: &str, extra: Option<String>) -> Value {
    let st = app.state::<AppState>();
    let Some(g) = st.game(key) else {
        return json!({ "error": "Jeu inconnu : relance une synchronisation" });
    };
    // Options de lancement : applis à fermer / ouvrir avant de jouer, arguments en plus
    let extra = if kind == "play" {
        let args = crate::pages::manage::before_launch(&st, key);
        Some(
            format!("{args} {}", extra.unwrap_or_default())
                .trim()
                .to_string(),
        )
        .filter(|a| !a.is_empty())
    } else {
        extra
    };
    let result = crate::install_commands::direct_action(app, &g, kind)
        .unwrap_or_else(|| launch::run(&g, kind, extra.as_deref()).map(|_| json!({ "ok": true })));
    result.unwrap_or_else(|e| {
        if kind == "play" {
            let _ = app.emit("toast", format!("Impossible de lancer {} : {e}", g.name));
        }
        json!({ "error": e })
    })
}

#[tauri::command]
pub fn open_store_home() -> Res<()> {
    open::that_detached("steam://store").map_err(|e| e.to_string())
}

/// On n'ouvre que https et steam : jamais file:, ms-* ou un protocole qui lancerait un programme.
#[tauri::command]
pub fn open_url(url: String) -> bool {
    let ok = (url.starts_with("https://")
        && !url[8..].split('/').next().unwrap_or("").contains('@'))
        || url.starts_with("steam://");
    ok && !url.contains(char::is_whitespace) && open::that_detached(&url).is_ok()
}

#[tauri::command]
pub fn open_folder(st: State<AppState>, key: String) {
    if let Some(dir) = st
        .game(&key)
        .and_then(|g| g.install_dir)
        .filter(|d| d.is_dir())
    {
        let _ = open::that_detached(dir);
    }
}

#[tauri::command]
pub fn prefs_get(st: State<AppState>) -> Value {
    let p = st.prefs.read();
    let key = p["apiKey"].as_str().unwrap_or("");
    let masked = if key.is_empty() {
        String::new()
    } else {
        format!("••••{}", &key[key.len().saturating_sub(4)..])
    };
    json!({ "steamId": p["steamId"], "apiKey": masked, "hasApiKey": !key.is_empty(), "system": prefs::system(&p), "settings": p.get("settings").cloned().unwrap_or(json!({})), "canAutostart": false })
}

#[tauri::command]
pub fn prefs_set(st: State<AppState>, patch: Value) -> Res<bool> {
    let patch = patch.as_object().cloned().ok_or("Réglages invalides")?;
    st.prefs.update(|p| {
        for (k, v) in patch {
            match k.as_str() {
                "system" if v.is_object() => {
                    let merged = prefs::merge(Some(&prefs::system(&Value::Object(p.clone()))), &v);
                    p.insert(k, merged);
                }
                "settings" if v.is_object() => {
                    let old = p.get("settings").cloned().unwrap_or(json!({}));
                    let mut merged = prefs::merge(Some(&old), &v);
                    // Sous-objets fusionnés un par un, comme dans la version Electron
                    for sub in ["notify", "overlay", "crosshair"] {
                        if v.get(sub).is_some_and(Value::is_object) {
                            merged[sub] = prefs::merge(old.get(sub), &v[sub]);
                        }
                    }
                    p.insert(k, merged);
                }
                "apiKey" | "steamId" => match v.as_str() {
                    _ if v.is_null() || v == "" => {
                        p.remove(&k);
                    }
                    Some(s) if s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric()) => {
                        p.insert(k, json!(s));
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    })?;
    Ok(true)
}

#[tauri::command]
pub fn local_get(st: State<AppState>) -> Value {
    st.prefs
        .read()
        .get("local")
        .cloned()
        .filter(Value::is_object)
        .unwrap_or(json!({}))
}

#[tauri::command]
pub fn local_set(st: State<AppState>, local: Value) -> Res<bool> {
    if !local.is_object() {
        return Err("Données locales invalides".into());
    }
    st.prefs.update(|p| {
        p.insert("local".into(), local);
    })?;
    Ok(true)
}

#[tauri::command]
pub fn themes_list(app: AppHandle, st: State<AppState>) -> Value {
    let assets = |p: &str| state::asset(&app, p);
    json!({ "themes": st.themes.list(&assets), "active": st.themes.active(&st.prefs.get("appearance"), &assets), "userDir": st.themes.user_dir })
}

#[tauri::command]
pub fn themes_set(app: AppHandle, st: State<AppState>, choice: Value) -> Res<Value> {
    let assets = |p: &str| state::asset(&app, p);
    let appearance = st
        .themes
        .choice(&choice, &st.prefs.get("appearance"), &assets)?;
    save_appearance(&app, &st, appearance)
}

#[tauri::command]
pub fn themes_reset(app: AppHandle, st: State<AppState>) -> Res<Value> {
    save_appearance(
        &app,
        &st,
        json!({ "theme": "graphite", "scheme": "", "options": {} }),
    )
}

fn save_appearance(app: &AppHandle, st: &AppState, appearance: Value) -> Res<Value> {
    st.prefs.update(|p| {
        p.insert("appearance".into(), appearance.clone());
    })?;
    let assets = |p: &str| state::asset(app, p);
    let active = st.themes.active(&appearance, &assets);
    let _ = app.emit("theme-changed", &active);
    Ok(active)
}

#[tauri::command]
pub fn themes_open_folder(st: State<AppState>) {
    let _ = open::that_detached(&st.themes.user_dir);
}

#[tauri::command]
pub fn app_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

#[tauri::command]
pub fn fullscreen(app: AppHandle, on: Option<bool>) -> bool {
    let Some(w) = app.get_webview_window(window::MAIN) else {
        return false;
    };
    let next = on.unwrap_or_else(|| !w.is_fullscreen().unwrap_or(false));
    let _ = w.set_fullscreen(next);
    next
}

#[tauri::command]
pub fn log_js_error(msg: String) {
    eprintln!("[interface] {}", msg.chars().take(2000).collect::<String>());
}
