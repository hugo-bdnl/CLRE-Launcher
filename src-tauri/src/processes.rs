//! Noms des processus en cours, via l'API Windows (instantané ToolHelp) : moins d'une milliseconde,
//! là où l'ancienne version lançait qprocess puis tasklist toutes les 5 s.

use std::collections::HashSet;
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};

/// Noms d'exécutables en cours (en minuscules, ex. « valorant.exe »).
pub fn running_names() -> HashSet<String> {
    let mut names = HashSet::new();
    // SAFETY : instantané en lecture seule, fermé avant de sortir ; la structure est initialisée
    // avec sa taille comme l'exige l'API.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return names;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut entry) != 0;
        while ok {
            let len = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            names.insert(String::from_utf16_lossy(&entry.szExeFile[..len]).to_lowercase());
            ok = Process32NextW(snap, &mut entry) != 0;
        }
        CloseHandle(snap);
    }
    names
}

#[cfg(test)]
mod tests {
    #[test]
    fn voit_son_propre_processus() {
        let me = std::env::current_exe()
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_lowercase();
        assert!(super::running_names().contains(&me));
    }
}
