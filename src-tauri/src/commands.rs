//! Commandes appelées par l'interface (window.launcher.* dans ui/bridge.js).
//! Tout ce qui vient de la page est validé ici : clés, adresses, réglages.

use crate::state::{self, AppState, GameRef};
use crate::{prefs, steam, window};
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager, State};

const PLATFORMS: [&str; 11] = ["steam", "epic", "gog", "ubisoft", "ea", "xbox", "battlenet", "riot", "amazon", "itch", "custom"];

type Res<T> = Result<T, String>;

#[tauri::command]
pub async fn library(app: AppHandle, fresh: Option<bool>) -> Res<Value> {
    let _ = fresh; // pas de cache réseau à vider tant que la Web API n'est pas portée
    tauri::async_runtime::spawn_blocking(move || build_library(&app)).await.map_err(|e| e.to_string())?
}

fn build_library(app: &AppHandle) -> Res<Value> {
    let st = app.state::<AppState>();
    let p = st.prefs.read();
    let steam_path = st.steam_path().ok_or("Steam introuvable sur ce PC.")?;
    let lib = steam::library::load(&steam_path, p["steamId"].as_str())?;
    st.set_games(lib.games.iter().map(|g| (g.key.clone(), GameRef { store: g.store, appid: g.appid, install_dir: g.install_dir.clone() })).collect());

    let mut out = serde_json::to_value(&lib).map_err(|e| e.to_string())?;
    // Jaquettes choisies à la main
    if let (Some(games), Some(covers)) = (out["games"].as_array_mut(), p["coverOverrides"].as_object()) {
        for g in games.iter_mut() {
            if let Some(c) = g["key"].as_str().and_then(|k| covers.get(k)).cloned() {
                g["art"]["cover"] = c;
                g["coverCustom"] = json!(true);
            }
        }
    }
    let steam_count = lib.games.len();
    let platforms: Vec<Value> = PLATFORMS.iter().map(|s| json!({ "id": s, "count": if *s == "steam" { steam_count } else { 0 } })).collect();
    let extra = json!({
        "platforms": platforms,
        "running": st.running(),
        "runningAppId": steam::running_app_id(),
        "syncedAt": SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0),
        "steamError": Value::Null,
        "apiError": Value::Null,
        "hasApiKey": p["apiKey"].as_str().is_some_and(|k| !k.is_empty()),
        "canAutostart": false,
    });
    if let (Some(o), Some(e)) = (out.as_object_mut(), extra.as_object()) {
        o.extend(e.clone());
    }
    Ok(out)
}

#[tauri::command]
pub fn game_action(st: State<AppState>, key: String, kind: String, extra: Option<String>) -> Res<Value> {
    let g = st.game(&key).ok_or("Jeu inconnu : relance une synchronisation")?;
    if g.store != "steam" {
        return Err("Plateforme pas encore prise en charge".into());
    }
    let id = g.appid;
    let uri = match kind.as_str() {
        // Avec des arguments, Steam les transmet via steam://run/<id>//<args>/
        "play" => match extra.filter(|a| !a.trim().is_empty()) {
            Some(args) => format!("steam://run/{id}//{}/", percent_encoding::utf8_percent_encode(&args, percent_encoding::NON_ALPHANUMERIC)),
            None => format!("steam://rungameid/{id}"),
        },
        "install" => format!("steam://install/{id}"),
        "uninstall" => format!("steam://uninstall/{id}"),
        "store" => format!("steam://store/{id}"),
        "details" => format!("steam://nav/games/details/{id}"),
        _ => return Err("Action inconnue".into()),
    };
    open::that_detached(&uri).map_err(|e| format!("Steam ne répond pas : {e}"))?;
    Ok(json!({ "ok": true }))
}

#[tauri::command]
pub fn open_store_home() -> Res<()> {
    open::that_detached("steam://store").map_err(|e| e.to_string())
}

/// On n'ouvre que https et steam : jamais file:, ms-* ou un protocole qui lancerait un programme.
#[tauri::command]
pub fn open_url(url: String) -> bool {
    let ok = (url.starts_with("https://") && !url[8..].split('/').next().unwrap_or("").contains('@')) || url.starts_with("steam://");
    ok && !url.contains(char::is_whitespace) && open::that_detached(&url).is_ok()
}

#[tauri::command]
pub fn open_folder(st: State<AppState>, key: String) {
    if let Some(dir) = st.game(&key).and_then(|g| g.install_dir).filter(|d| d.is_dir()) {
        let _ = open::that_detached(dir);
    }
}

#[tauri::command]
pub fn prefs_get(st: State<AppState>) -> Value {
    let p = st.prefs.read();
    let key = p["apiKey"].as_str().unwrap_or("");
    let masked = if key.is_empty() { String::new() } else { format!("••••{}", &key[key.len().saturating_sub(4)..]) };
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
    st.prefs.read().get("local").cloned().filter(Value::is_object).unwrap_or(json!({}))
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
    let appearance = st.themes.choice(&choice, &st.prefs.get("appearance"), &assets)?;
    save_appearance(&app, &st, appearance)
}

#[tauri::command]
pub fn themes_reset(app: AppHandle, st: State<AppState>) -> Res<Value> {
    save_appearance(&app, &st, json!({ "theme": "graphite", "scheme": "", "options": {} }))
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
    let Some(w) = app.get_webview_window(window::MAIN) else { return false };
    let next = on.unwrap_or_else(|| !w.is_fullscreen().unwrap_or(false));
    let _ = w.set_fullscreen(next);
    next
}

#[tauri::command]
pub fn log_js_error(msg: String) {
    eprintln!("[interface] {}", msg.chars().take(2000).collect::<String>());
}
