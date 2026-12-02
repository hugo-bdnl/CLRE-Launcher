//! Commandes des pages secondaires (window.launcher.* dans ui/bridge.js). Celles qui lisent le
//! disque en grand ou appellent le réseau tournent hors du fil principal.

use crate::pages::{history, hltb, manage, steam_extras, store};
use crate::sessions::Session;
use crate::state::AppState;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;

type Res<T> = Result<T, String>;

/// Exécute `f` avec l'état de l'appli, hors du fil principal.
async fn bg<T: Send + 'static>(
    app: AppHandle,
    f: impl FnOnce(&AppState) -> T + Send + 'static,
) -> Res<T> {
    tauri::async_runtime::spawn_blocking(move || f(&app.state::<AppState>()))
        .await
        .map_err(|e| e.to_string())
}

// ---------- Historique ----------

#[tauri::command]
pub fn sessions(st: State<AppState>) -> Vec<Session> {
    st.sessions
        .lock()
        .map(|s| s.list().to_vec())
        .unwrap_or_default()
}

#[tauri::command]
pub async fn journal(app: AppHandle, key: Option<String>) -> Res<Vec<Value>> {
    bg(app, move |st| history::journal(st, key.as_deref())).await
}

#[tauri::command]
pub async fn disks(app: AppHandle) -> Res<Vec<Value>> {
    bg(app, history::disks).await
}

#[tauri::command]
pub async fn screenshots(app: AppHandle, key: String) -> Res<Vec<Value>> {
    bg(app, move |st| {
        let ok = key.bytes().all(|b| b.is_ascii_digit())
            && st.game(&key).is_some_and(|g| g.store == "steam");
        match (ok, crate::pages::steam_account(st)) {
            (true, Some((steam, account))) => history::screenshots(&steam, &account, &key),
            _ => Vec::new(),
        }
    })
    .await
}

#[tauri::command]
pub async fn screenshots_all(app: AppHandle) -> Res<Vec<Value>> {
    bg(app, history::screenshots_all).await
}

/// Ouvre une capture Steam dans la visionneuse de Windows (uniquement dans le dossier des captures).
#[tauri::command]
pub fn open_screenshot(st: State<AppState>, file: String) -> bool {
    let Some((steam, account)) = crate::pages::steam_account(&st) else {
        return false;
    };
    let root = steam
        .join("userdata")
        .join(account)
        .join("760")
        .join("remote");
    let (Ok(real), Ok(root)) = (Path::new(&file).canonicalize(), root.canonicalize()) else {
        return false;
    };
    let image = real
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ["jpg", "jpeg", "png"].contains(&e.to_ascii_lowercase().as_str()));
    image && real.starts_with(root) && open::that_detached(real).is_ok()
}

// ---------- Fiche Steam ----------

#[tauri::command]
pub async fn news(app: AppHandle, key: String) -> Res<Value> {
    bg(app, move |st| steam_extras::news_for(st, &key)).await
}

#[tauri::command]
pub async fn news_home(app: AppHandle) -> Res<Vec<Value>> {
    bg(app, steam_extras::news_home).await
}

#[tauri::command]
pub async fn achievements(app: AppHandle, key: String) -> Res<Value> {
    bg(app, move |st| steam_extras::achievements(st, &key)).await
}

#[tauri::command]
pub async fn workshop(app: AppHandle, key: String) -> Res<Vec<Value>> {
    bg(app, move |st| steam_extras::workshop(st, &key)).await
}

#[tauri::command]
pub fn open_mod(id: String) -> bool {
    !id.is_empty()
        && id.len() < 24
        && id.bytes().all(|b| b.is_ascii_digit())
        && open::that_detached(format!(
            "https://steamcommunity.com/sharedfiles/filedetails/?id={id}"
        ))
        .is_ok()
}

#[tauri::command]
pub async fn showcase(app: AppHandle) -> Res<Value> {
    bg(app, steam_extras::showcase).await
}

// ---------- Fiche enrichie ----------

#[tauri::command]
pub async fn store_details(app: AppHandle, key: String) -> Res<Value> {
    bg(app, move |st| {
        match st.game(&key).as_ref().and_then(crate::pages::steam_app_id) {
            None => json!({ "error": "nosteam" }),
            Some(id) => store::details(id).unwrap_or_else(|e| json!({ "error": e })),
        }
    })
    .await
}

#[tauri::command]
pub async fn pc_specs(app: AppHandle, key: String) -> Res<Value> {
    bg(app, move |st| {
        let dir = st
            .game(&key)
            .and_then(|g| g.install_dir)
            .or_else(|| st.steam_path())
            .unwrap_or_else(|| PathBuf::from(r"C:\"));
        store::pc_specs(&dir)
    })
    .await
}

#[tauri::command]
pub async fn howlong(app: AppHandle, key: String) -> Res<Value> {
    bg(app, move |st| hltb::get(st, &key)).await
}

// ---------- Gestion des jeux ----------

async fn pick_file(
    app: AppHandle,
    title: &'static str,
    filter: &'static str,
    exts: &'static [&'static str],
) -> Res<Option<String>> {
    tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_title(title)
            .add_filter(filter, exts)
            .blocking_pick_file()
            .and_then(|p| p.into_path().ok())
            .map(|p| p.to_string_lossy().to_string())
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn pick_exe(app: AppHandle) -> Res<Option<String>> {
    pick_file(
        app,
        "Choisir le programme",
        "Programmes",
        &manage::LAUNCH_EXT,
    )
    .await
}

#[tauri::command]
pub async fn pick_image(app: AppHandle) -> Res<Option<String>> {
    pick_file(app, "Choisir une image", "Images", &manage::IMAGE_EXT).await
}

#[tauri::command]
pub async fn pick_folder(app: AppHandle) -> Res<Option<String>> {
    tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_title("Choisir un dossier")
            .blocking_pick_folder()
            .and_then(|p| p.into_path().ok())
            .map(|p| p.to_string_lossy().to_string())
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn add_custom(st: State<AppState>, game: Value) -> Res<String> {
    manage::add_custom(&st, &game)
}

#[tauri::command]
pub fn remove_custom(st: State<AppState>, key: String) -> Res<bool> {
    manage::remove_custom(&st, &key)
}

#[tauri::command]
pub fn get_launch_opts(st: State<AppState>, key: String) -> Value {
    manage::launch_opts(&st, &key)
}

#[tauri::command]
pub fn set_launch_opts(st: State<AppState>, key: String, opts: Value) -> Res<bool> {
    manage::set_launch_opts(&st, &key, &opts)
}

/// Choisit une image et en fait la jaquette du jeu (false si l'utilisateur annule).
#[tauri::command]
pub async fn set_cover(app: AppHandle, key: String) -> Res<bool> {
    let Some(file) = pick_file(
        app.clone(),
        "Choisir une jaquette (format portrait)",
        "Images",
        &manage::IMAGE_EXT,
    )
    .await?
    else {
        return Ok(false);
    };
    manage::set_cover(&app.state::<AppState>(), &key, Path::new(&file))
}

#[tauri::command]
pub fn reset_cover(st: State<AppState>, key: String) -> Res<bool> {
    manage::reset_cover(&st, &key)
}

#[tauri::command]
pub fn create_shortcut(st: State<AppState>, key: String) -> Res<String> {
    manage::create_shortcut(&st, &key).map(|p| p.to_string_lossy().to_string())
}
