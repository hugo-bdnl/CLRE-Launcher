//! Actions qui demandent les droits administrateur (installateurs et désinstalleurs GOG, registre GOG).
//! Le launcher se relance lui-même en administrateur avec une commande précise : une seule
//! autorisation Windows, et les arguments ne passent par aucun fichier qu'un autre programme
//! pourrait modifier entre-temps. Le processus administrateur revérifie tout ce qu'il reçoit.

use super::windows::{self, quote_arg, ELEVATION_CANCELLED};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_ALL_ACCESS, KEY_READ};
use winreg::RegKey;

const INSTALL: &str = "--gog-install";
const UNINSTALL: &str = "--gog-uninstall";
const INNO_SILENT: [&str; 3] = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"];
const GOG_GAMES: &str = r"SOFTWARE\WOW6432Node\GOG.com\Games";

fn digits(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_digit())
}

fn relaunch(args: &[String]) -> i32 {
    let Ok(me) = std::env::current_exe() else {
        return -1;
    };
    windows::run_elevated(
        &me,
        &args
            .iter()
            .map(|a| quote_arg(a))
            .collect::<Vec<_>>()
            .join(" "),
        None,
    )
}

/// Installe le jeu (et ses DLC) dans `dir`. La présence de goggame-<id>.info prouve la réussite :
/// certains installateurs finissent avec un code non nul alors que tout s'est bien passé.
pub fn install(dir: &Path, setups: &[PathBuf], id: &str) -> Result<(), String> {
    let mut args = vec![
        INSTALL.to_string(),
        dir.to_string_lossy().into(),
        id.to_string(),
    ];
    args.extend(setups.iter().map(|s| s.to_string_lossy().to_string()));
    let code = relaunch(&args);
    if super::gog::installed(dir, id) || code == 0 {
        return Ok(());
    }
    Err(if code == ELEVATION_CANCELLED {
        "Installation annulée : Windows n’a pas eu l’autorisation".into()
    } else {
        format!("L’installateur a échoué (code {code})")
    })
}

pub fn uninstall(dir: &Path, id: &str) -> Result<(), String> {
    if !digits(id) {
        return Err("Identifiant GOG invalide".into());
    }
    let code = relaunch(&[
        UNINSTALL.to_string(),
        dir.to_string_lossy().into(),
        id.to_string(),
    ]);
    if super::gog::installed(dir, id) {
        return Err(if code == ELEVATION_CANCELLED {
            "Désinstallation annulée : Windows n’a pas eu l’autorisation".into()
        } else {
            "La désinstallation a échoué".into()
        });
    }
    // Dossier vide laissé par le désinstalleur
    if std::fs::read_dir(dir).is_ok_and(|mut d| d.next().is_none()) {
        let _ = std::fs::remove_dir(dir);
    }
    Ok(())
}

/// Point d'entrée du processus administrateur : renvoie le code de sortie si les arguments
/// demandent une de ces actions, sinon None (démarrage normal du launcher).
pub fn run_from_args() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some(INSTALL) => Some(run_install(&args[1..])),
        Some(UNINSTALL) => Some(run_uninstall(&args[1..])),
        _ => None,
    }
}

fn run_install(args: &[String]) -> i32 {
    let [dir, id, setups @ ..] = args else {
        return 2;
    };
    let dir = PathBuf::from(dir);
    // Seulement des installateurs téléchargés par le launcher (dossier .clre-downloads\<id>)
    let valid = |s: &Path| {
        s.is_absolute()
            && s.is_file()
            && s.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"))
            && s.parent().is_some_and(|p| {
                p.file_name().is_some_and(|n| n == id.as_str())
                    && p.parent()
                        .is_some_and(|pp| pp.file_name().is_some_and(|n| n == ".clre-downloads"))
            })
    };
    let setups: Vec<PathBuf> = setups.iter().map(PathBuf::from).collect();
    if !dir.is_absolute() || !digits(id) || setups.is_empty() || !setups.iter().all(|s| valid(s)) {
        return 2;
    }
    let mut first = None;
    for setup in &setups {
        let code = Command::new(setup)
            .args(INNO_SILENT)
            .args(["/SP-", "/NOICONS"])
            .raw_arg(format!("/DIR={}", quote_arg(&dir.to_string_lossy())))
            .status()
            .map(|s| s.code().unwrap_or(1))
            .unwrap_or(1);
        first.get_or_insert(code);
    }
    first.unwrap_or(1)
}

fn run_uninstall(args: &[String]) -> i32 {
    let [dir, id] = args else { return 2 };
    let dir = PathBuf::from(dir);
    if !dir.is_absolute() || !digits(id) {
        return 2;
    }
    // Désinstalleurs Inno du jeu et des DLC (unins000.exe, unins001.exe…), les DLC d'abord
    let mut unins: Vec<PathBuf> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_lowercase();
            n.starts_with("unins")
                && n.ends_with(".exe")
                && n[5..n.len() - 4].chars().all(|c| c.is_ascii_digit())
        })
        .collect();
    unins.sort();
    unins.reverse();
    for u in &unins {
        let _ = Command::new(u).args(INNO_SILENT).status();
    }
    if !super::gog::installed(&dir, id) {
        remove_registry_entries(id);
    }
    0
}

/// Retire du registre GOG les entrées restantes du jeu et de ses DLC.
fn remove_registry_entries(id: &str) {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let Ok(games) = hklm.open_subkey_with_flags(GOG_GAMES, KEY_READ | KEY_ALL_ACCESS) else {
        return;
    };
    let names: Vec<String> = games.enum_keys().flatten().collect();
    for name in names {
        let Ok(k) = games.open_subkey(&name) else {
            continue;
        };
        let get = |v: &str| k.get_value::<String, _>(v).unwrap_or_default();
        if get("gameID") == id || get("dependsOn") == id {
            let _ = games.delete_subkey_all(&name);
        }
    }
}
