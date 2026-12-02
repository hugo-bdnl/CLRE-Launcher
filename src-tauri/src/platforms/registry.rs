//! Lecture du registre Windows, directe (l'ancienne version lançait reg.exe et analysait son texte).

use std::collections::HashMap;
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};
use winreg::types::FromRegValue;
use winreg::RegKey;

/// Valeurs texte d'une clé, noms en l'état.
pub type Values = HashMap<String, String>;

fn root(hive: &str) -> Option<RegKey> {
    match hive {
        "HKLM" => Some(RegKey::predef(HKEY_LOCAL_MACHINE)),
        "HKCU" => Some(RegKey::predef(HKEY_CURRENT_USER)),
        _ => None,
    }
}

pub fn values_of(key: &RegKey) -> Values {
    key.enum_values()
        .flatten()
        .filter_map(|(name, v)| {
            String::from_reg_value(&v)
                .ok()
                .map(|s| (name, s.trim_end_matches('\0').trim().to_string()))
        })
        .collect()
}

/// Sous-clés directes de `hive\path` avec leurs valeurs : [(nom de la sous-clé, valeurs)].
pub fn subkeys(hive: &str, path: &str) -> Vec<(String, Values)> {
    let Some(parent) = root(hive).and_then(|r| r.open_subkey_with_flags(path, KEY_READ).ok())
    else {
        return Vec::new();
    };
    parent
        .enum_keys()
        .flatten()
        .filter_map(|name| {
            parent
                .open_subkey_with_flags(&name, KEY_READ)
                .ok()
                .map(|k| (name, values_of(&k)))
        })
        .collect()
}

/// Programmes installés (clés Uninstall, 64 et 32 bits, machine et utilisateur).
pub fn uninstall_entries() -> Vec<Values> {
    [
        (
            "HKLM",
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            "HKLM",
            r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            "HKCU",
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
    ]
    .iter()
    .flat_map(|(hive, path)| subkeys(hive, path))
    .map(|(_, v)| v)
    .collect()
}
