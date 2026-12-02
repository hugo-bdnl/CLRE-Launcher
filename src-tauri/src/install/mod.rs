//! Installation des jeux GOG et Epic sans leur launcher : connexion, file de téléchargement,
//! installation, désinstallation. Les deux files sont présentées ensemble dans « Téléchargements ».

pub mod elevated;
pub mod epic;
pub mod gog;
pub mod login;
pub mod windows;

use crate::state::AppState;
use serde::Serialize;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

pub const MIB: f64 = 1024.0 * 1024.0;
const EMIT_EVERY: Duration = Duration::from_millis(900);

/// Une ligne de la page Téléchargements (même forme que la version Electron).
#[derive(Debug, Clone, Serialize)]
pub struct DownloadView {
    pub key: String,
    pub name: String,
    pub store: &'static str,
    pub phase: String,
    pub error: String,
    pub kind: &'static str,
    pub bytes: f64,
    pub total: f64,
    pub progress: f64,
    pub remaining: f64,
    pub active: bool,
    pub speed: f64,
}

/// Dossier d'installation choisi dans les réglages (`gogDir` / `epicDir`), sinon C:\GOG Games, C:\Epic Games.
pub fn install_dir(prefs: &Value, key: &str, default_name: &str) -> PathBuf {
    prefs["settings"][key]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
            PathBuf::from(format!(r"{drive}\{default_name}"))
        })
}

/// Nom de dossier sans caractère interdit par Windows.
pub fn safe_name(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .filter(|c| {
            !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') && !c.is_control()
        })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches(['.', ' ']).to_string();
    if trimmed.is_empty() {
        "Jeu".into()
    } else {
        trimmed
    }
}

pub fn all_downloads(app: &AppHandle) -> Vec<DownloadView> {
    let st = app.state::<AppState>();
    let mut list = st.gog.list();
    list.extend(st.epic.list());
    list
}

static LAST_EMIT: Mutex<Option<Instant>> = Mutex::new(None);

/// Prévient la page que la liste a changé (au plus ~une fois par seconde, sauf `force`).
pub fn emit(app: &AppHandle, force: bool) {
    if let Ok(mut last) = LAST_EMIT.lock() {
        if !force && last.is_some_and(|t| t.elapsed() < EMIT_EVERY) {
            return;
        }
        *last = Some(Instant::now());
    }
    let _ = app.emit("downloads", all_downloads(app));
}

/// Fin d'une installation : message et bibliothèque rafraîchie.
pub fn done(app: &AppHandle, name: &str) {
    emit(app, true);
    let _ = app.emit(
        "toast",
        format!("{name} est installé, tu peux lancer le jeu"),
    );
    let _ = app.emit("library-changed", ());
}

/// Agent HTTP commun : les codes d'erreur sont traités par l'appelant (reprise, 416…).
pub fn agent(timeout_secs: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(timeout_secs)))
        .http_status_as_error(false)
        .user_agent("CLRE-Launcher")
        .build()
        .new_agent()
}

/// Espace libre sur le disque qui contient `dir` (None si inconnu).
pub fn free_space(dir: &std::path::Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    let root: Vec<u16> = dir
        .ancestors()
        .last()?
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut free = 0u64;
    // SAFETY : chemin UTF-16 terminé par 0 ; les autres sorties sont facultatives (nulles).
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            root.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(free)
}
