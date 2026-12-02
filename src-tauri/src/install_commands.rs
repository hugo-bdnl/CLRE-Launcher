//! Commandes de la page pour GOG et Epic sans leur launcher (window.launcher.gog* / epic*),
//! et installation / désinstallation demandées depuis la fiche d'un jeu.

use crate::game::Game;
use crate::install::{self, epic, gog::Gog, login};
use crate::state::AppState;
use serde_json::{json, Value};
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;

type Res<T> = Result<T, String>;

fn gog_dir(st: &AppState) -> PathBuf {
    install::install_dir(&st.prefs.read(), "gogDir", "GOG Games")
}
fn epic_dir(st: &AppState) -> PathBuf {
    install::install_dir(&st.prefs.read(), "epicDir", "Epic Games")
}

/// Les connexions et téléchargements bloquent : ils tournent hors du fil de l'interface.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Res<T> + Send + 'static) -> Res<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())?
}

fn connected(app: &AppHandle) {
    let _ = app.emit("library-changed", ());
}

// ---------- GOG ----------
#[tauri::command]
pub fn gog_status(st: State<AppState>) -> Value {
    st.gog.status(&gog_dir(&st))
}

#[tauri::command]
pub async fn gog_login(app: AppHandle) -> Res<Value> {
    blocking(move || {
        let code = login::wait_for_code(
            &app,
            "gog-login",
            "Connexion à GOG",
            &Gog::auth_url(),
            None,
            |u| login::query_code(u, "https://embed.gog.com/on_login_success", "code"),
        )?;
        let st = app.state::<AppState>();
        st.gog.finish_login(&code)?;
        connected(&app);
        Ok(st.gog.status(&gog_dir(&st)))
    })
    .await
}

#[tauri::command]
pub fn gog_login_browser() -> Res<()> {
    open::that_detached(Gog::auth_url()).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn gog_login_code(app: AppHandle, text: String) -> Res<Value> {
    blocking(move || {
        let st = app.state::<AppState>();
        st.gog.finish_login(&Gog::code_from_pasted(&text)?)?;
        connected(&app);
        Ok(st.gog.status(&gog_dir(&st)))
    })
    .await
}

#[tauri::command]
pub fn gog_logout(app: AppHandle, st: State<AppState>) -> Value {
    st.gog.logout();
    connected(&app);
    st.gog.status(&gog_dir(&st))
}

#[tauri::command]
pub fn gog_pause(app: AppHandle, st: State<AppState>, key: String) {
    st.gog.pause(&app, &key);
}
#[tauri::command]
pub fn gog_resume(app: AppHandle, st: State<AppState>, key: String) {
    st.gog.resume(&app, &key);
}
#[tauri::command]
pub async fn gog_cancel(app: AppHandle, key: String) -> Res<()> {
    blocking(move || {
        app.state::<AppState>().gog.cancel(&app, &key);
        Ok(())
    })
    .await
}

// ---------- Epic ----------
#[tauri::command]
pub fn epic_status(st: State<AppState>) -> Value {
    st.epic.status(&epic_dir(&st))
}

#[tauri::command]
pub async fn epic_login(app: AppHandle) -> Res<Value> {
    blocking(move || {
        let st = app.state::<AppState>();
        st.epic.ensure_bin()?; // avant la fenêtre : une erreur de téléchargement s'affiche tout de suite
        let code = login::wait_for_code(
            &app,
            "epic-login",
            "Connexion à Epic Games",
            &epic::auth_url(),
            Some(&epic::login_script()),
            |u| login::query_code(u, login::CODE_SINK, "c"),
        )?;
        st.epic.finish_login(&code)?;
        connected(&app);
        Ok(st.epic.status(&epic_dir(&st)))
    })
    .await
}

#[tauri::command]
pub fn epic_login_browser() -> Res<()> {
    open::that_detached(epic::auth_url()).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn epic_login_code(app: AppHandle, text: String) -> Res<Value> {
    blocking(move || {
        let st = app.state::<AppState>();
        st.epic.finish_login(&epic::code_from_pasted(&text)?)?;
        connected(&app);
        Ok(st.epic.status(&epic_dir(&st)))
    })
    .await
}

#[tauri::command]
pub async fn epic_logout(app: AppHandle) -> Res<Value> {
    blocking(move || {
        let st = app.state::<AppState>();
        st.epic.logout();
        connected(&app);
        Ok(st.epic.status(&epic_dir(&st)))
    })
    .await
}

#[tauri::command]
pub fn epic_pause(app: AppHandle, st: State<AppState>, key: String) {
    st.epic.pause(&app, &key);
}
#[tauri::command]
pub fn epic_resume(app: AppHandle, st: State<AppState>, key: String) {
    st.epic.resume(&app, &key);
}
#[tauri::command]
pub async fn epic_cancel(app: AppHandle, key: String) -> Res<()> {
    blocking(move || {
        app.state::<AppState>().epic.cancel(&app, &key);
        Ok(())
    })
    .await
}

/// Installer via le Epic Games Launcher (choix proposé à côté de l'installation directe)
#[tauri::command]
pub fn epic_install_egl(st: State<AppState>, key: String) -> Res<()> {
    let g = st
        .game(&key)
        .filter(|g| g.store == "epic")
        .ok_or("Jeu inconnu")?;
    open::that_detached(crate::platforms::epic::uri(&g, "install")).map_err(|e| e.to_string())
}

// ---------- Dossiers et liste ----------
async fn pick_dir(
    app: AppHandle,
    setting: &'static str,
    title: &'static str,
    current: PathBuf,
) -> Res<Option<String>> {
    blocking(move || {
        let picked = app
            .dialog()
            .file()
            .set_title(title)
            .set_directory(&current)
            .blocking_pick_folder();
        let Some(path) = picked.and_then(|p| p.into_path().ok()) else {
            return Ok(None);
        };
        let path = path.to_string_lossy().to_string();
        app.state::<AppState>().prefs.update(|p| {
            let mut s = p
                .get("settings")
                .cloned()
                .filter(Value::is_object)
                .unwrap_or_else(|| json!({}));
            s[setting] = json!(path.clone());
            p.insert("settings".into(), s);
        })?;
        Ok(Some(path))
    })
    .await
}

#[tauri::command]
pub async fn gog_pick_dir(app: AppHandle) -> Res<Option<String>> {
    let current = gog_dir(&app.state::<AppState>());
    pick_dir(
        app,
        "gogDir",
        "Dossier d’installation des jeux GOG",
        current,
    )
    .await
}

#[tauri::command]
pub async fn epic_pick_dir(app: AppHandle) -> Res<Option<String>> {
    let current = epic_dir(&app.state::<AppState>());
    pick_dir(
        app,
        "epicDir",
        "Dossier d’installation des jeux Epic",
        current,
    )
    .await
}

#[tauri::command]
pub fn downloads(app: AppHandle) -> Vec<install::DownloadView> {
    install::all_downloads(&app)
}

// ---------- Depuis la fiche d'un jeu ----------
/// Installe, met à jour, lance ou désinstalle sans le launcher de la plateforme quand c'est possible.
/// Renvoie None quand l'action doit passer par le moyen habituel (protocole du client).
pub fn direct_action(app: &AppHandle, g: &Game, kind: &str) -> Option<Res<Value>> {
    let st = app.state::<AppState>();
    let queued = |r: Res<()>| Some(r.map(|_| json!({ "queued": true })));
    match (g.store, kind) {
        ("epic", "play") if g.via_legendary && g.needs_update => {
            queued(
                st.epic
                    .enqueue(app, g.app_name.as_deref()?, &g.name, &epic_dir(&st), true),
            )
        }
        ("epic", "play") if g.via_legendary => Some(
            st.epic
                .launch(g.app_name.as_deref()?)
                .map(|_| json!({ "ok": true })),
        ),
        ("epic", "uninstall") if g.via_legendary => {
            Some(st.epic.uninstall(g.app_name.as_deref()?).map(|_| {
                let _ = app.emit("library-changed", ());
                json!({ "ok": true })
            }))
        }
        ("epic", "install") => {
            if !st.epic.connected() {
                return Some(Ok(json!({ "needLogin": true })));
            }
            queued(
                st.epic
                    .enqueue(app, g.app_name.as_deref()?, &g.name, &epic_dir(&st), false),
            )
        }
        ("gog", "install") => {
            if !st.gog.connected() {
                return Some(Ok(json!({ "needLogin": true })));
            }
            queued(
                st.gog
                    .enqueue(app, g.platform_id.as_deref()?, &g.name, &gog_dir(&st), None),
            )
        }
        // Installé par un installateur GOG (goggame-<id>.info) : désinstalleur du jeu, sans GOG Galaxy
        ("gog", "uninstall")
            if g.install_dir
                .as_deref()
                .zip(g.platform_id.as_deref())
                .is_some_and(|(d, id)| install::gog::installed(d, id)) =>
        {
            let dir = g.install_dir.clone()?;
            Some(
                install::elevated::uninstall(&dir, g.platform_id.as_deref()?).map(|_| {
                    let _ = app.emit("library-changed", ());
                    json!({ "ok": true })
                }),
            )
        }
        _ => None,
    }
}
