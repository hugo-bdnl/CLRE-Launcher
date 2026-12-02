//! Bibliothèque Steam lue directement dans les fichiers du client : aucun compte ni clé requis.

pub mod appinfo;
pub mod art;
pub mod binkv;
pub mod library;
pub mod stats;
pub mod vdf;

use std::path::PathBuf;
use winreg::enums::HKEY_CURRENT_USER;
use winreg::RegKey;

const STEAM_KEY: &str = r"Software\Valve\Steam";

/// Dossier d'installation de Steam (registre, sinon emplacements habituels).
pub fn find_steam_path() -> Option<PathBuf> {
    let from_reg = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(STEAM_KEY)
        .and_then(|k| k.get_value::<String, _>("SteamPath"))
        .ok()
        .map(PathBuf::from);
    from_reg
        .into_iter()
        .chain([
            PathBuf::from(r"C:\Program Files (x86)\Steam"),
            PathBuf::from(r"C:\Program Files\Steam"),
        ])
        .find(|p| p.join("steamapps").is_dir())
}

/// Jeu Steam en cours (0 si aucun). Lecture directe du registre : quelques microsecondes,
/// au lieu d'un `reg.exe` lancé toutes les 5 s dans l'ancienne version.
pub fn running_app_id() -> u32 {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(STEAM_KEY)
        .and_then(|k| k.get_value::<u32, _>("RunningAppID"))
        .unwrap_or(0)
}
