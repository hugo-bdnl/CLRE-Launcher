//! Gestion des jeux : jeux ajoutés à la main, options de lancement, jaquettes perso, raccourcis
//! sur le Bureau. Tout chemin venu de la page est revérifié ici.

use crate::state::AppState;
use crate::steam::art;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const LAUNCH_EXT: [&str; 5] = ["exe", "lnk", "url", "bat", "cmd"];
pub const IMAGE_EXT: [&str; 4] = ["jpg", "jpeg", "png", "webp"];
const MAX_ARGS: usize = 500;
const MAX_OPEN: usize = 5;
const MAX_CLOSE: usize = 10;
const MAX_NAME: usize = 200;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

type Res<T> = Result<T, String>;

fn has_ext(p: &Path, exts: &[&str]) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| exts.contains(&e.to_ascii_lowercase().as_str()))
}

/// Programme choisi par l'utilisateur : chemin complet d'un fichier qui se lance et qui existe.
pub fn is_program(p: &str) -> bool {
    let path = Path::new(p);
    !p.contains('\0') && path.is_absolute() && has_ext(path, &LAUNCH_EXT) && path.is_file()
}

/// Nom de processus à fermer : « chrome.exe », sans chemin ni caractère spécial.
fn is_process_name(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower.len() > 4
        && lower.ends_with(".exe")
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || " _.()-".contains(c))
}

// ---------- Jeux ajoutés à la main ----------

fn covers_dir(st: &AppState) -> PathBuf {
    st.data_dir.join("covers")
}

/// Copie une image choisie dans le dossier du launcher ; renvoie son adresse (format partagé avec
/// la version Electron).
fn copy_cover(st: &AppState, src: &Path, stem: &str) -> Res<String> {
    if !src.is_absolute() || !has_ext(src, &IMAGE_EXT) || !src.is_file() {
        return Err("Choisis une image (.jpg, .png, .webp)".into());
    }
    let dir = covers_dir(st);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Dossier des jaquettes : {e}"))?;
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("jpg")
        .to_ascii_lowercase();
    let dest = dir.join(format!("{stem}.{ext}"));
    std::fs::copy(src, &dest).map_err(|e| format!("Copie de l’image impossible : {e}"))?;
    Ok(art::legacy_url(&dest))
}

fn stamp() -> String {
    let mut n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = Vec::new();
    while n > 0 {
        out.push(digits[(n % 36) as usize]);
        n /= 36;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

pub fn add_custom(st: &AppState, input: &Value) -> Res<String> {
    let exe = input["exe"].as_str().unwrap_or("");
    if !is_program(exe) {
        return Err("Choisis un programme qui existe (.exe, .lnk, .url, .bat)".into());
    }
    let default_name = Path::new(exe)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let name: String = input["name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&default_name)
        .chars()
        .take(MAX_NAME)
        .collect();
    let args: String = input["args"]
        .as_str()
        .unwrap_or("")
        .chars()
        .take(MAX_ARGS)
        .collect();
    let id = stamp();
    let cover = match input["cover"].as_str().filter(|c| !c.is_empty()) {
        Some(c) => copy_cover(st, Path::new(c), &id)?,
        None => String::new(),
    };
    let entry = json!({ "id": id, "name": name, "exe": exe, "args": args, "cover": cover });
    st.prefs.update(|p| {
        let mut list = p
            .get("customGames")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        list.push(entry);
        p.insert("customGames".into(), json!(list));
    })?;
    Ok(format!("custom:{id}"))
}

pub fn remove_custom(st: &AppState, key: &str) -> Res<bool> {
    let id = key.strip_prefix("custom:").unwrap_or(key).to_string();
    st.prefs.update(|p| {
        let list: Vec<Value> = p
            .get("customGames")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|c| c["id"].as_str() != Some(id.as_str()))
            .collect();
        p.insert("customGames".into(), json!(list));
    })?;
    Ok(true)
}

// ---------- Options de lancement ----------

pub fn launch_opts(st: &AppState, key: &str) -> Value {
    st.prefs.read()["launchOpts"]
        .get(key)
        .cloned()
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

/// Mêmes règles qu'à l'enregistrement dans la version Electron (et à l'import de données).
fn clean_opts(o: &Value) -> Value {
    let strings = |k: &str| {
        o[k].as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|v| v.as_str().map(String::from))
            .collect::<Vec<_>>()
    };
    let open: Vec<String> = strings("open")
        .into_iter()
        .filter(|p| is_program(p))
        .take(MAX_OPEN)
        .collect();
    let close: Vec<String> = strings("close")
        .into_iter()
        .filter(|p| is_process_name(p))
        .take(MAX_CLOSE)
        .collect();
    json!({ "args": o["args"].as_str().unwrap_or("").chars().take(MAX_ARGS).collect::<String>(), "open": open, "close": close })
}

pub fn set_launch_opts(st: &AppState, key: &str, o: &Value) -> Res<bool> {
    if st.game(key).is_none() {
        return Err("Jeu introuvable".into());
    }
    let clean = clean_opts(o);
    let empty = clean["args"] == ""
        && clean["open"].as_array().is_some_and(Vec::is_empty)
        && clean["close"].as_array().is_some_and(Vec::is_empty);
    st.prefs.update(|p| {
        let mut all = p
            .get("launchOpts")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_else(Map::new);
        if empty {
            all.remove(key);
        } else {
            all.insert(key.to_string(), clean);
        }
        p.insert("launchOpts".into(), Value::Object(all));
    })?;
    Ok(true)
}

/// Avant de jouer : ferme les applis demandées, ouvre les autres, renvoie les arguments du jeu.
pub fn before_launch(st: &AppState, key: &str) -> String {
    let o = clean_opts(&launch_opts(st, key));
    for proc in o["close"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        use std::os::windows::process::CommandExt;
        // Fermeture normale (sans /F) : l'appli peut enregistrer avant de quitter
        let _ = Command::new("taskkill")
            .args(["/IM", proc])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
    for exe in o["open"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if let Err(e) = crate::launch::start_program(Path::new(exe)) {
            eprintln!("Ouverture avant le jeu ({exe}) : {e}");
        }
    }
    o["args"].as_str().unwrap_or("").to_string()
}

// ---------- Jaquettes ----------

pub fn set_cover(st: &AppState, key: &str, file: &Path) -> Res<bool> {
    if st.game(key).is_none() {
        return Err("Jeu introuvable".into());
    }
    let safe: String = key
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let url = copy_cover(st, file, &format!("cover-{safe}-{}", stamp()))?;
    st.prefs.update(|p| {
        let mut all = p
            .get("coverOverrides")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_else(Map::new);
        all.insert(key.to_string(), json!(url));
        p.insert("coverOverrides".into(), Value::Object(all));
    })?;
    Ok(true)
}

pub fn reset_cover(st: &AppState, key: &str) -> Res<bool> {
    st.prefs.update(|p| {
        if let Some(all) = p.get_mut("coverOverrides").and_then(Value::as_object_mut) {
            all.remove(key);
        }
    })?;
    Ok(true)
}

// ---------- Raccourci sur le Bureau ----------

fn desktop() -> Option<PathBuf> {
    use winreg::enums::HKEY_CURRENT_USER;
    let k = winreg::RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders")
        .ok()?;
    k.get_value::<String, _>("Desktop")
        .ok()
        .map(PathBuf::from)
        .filter(|d| d.is_dir())
}

/// Raccourci qui relance le launcher avec `--play=<clé>` : le jeu démarre avec ses options et
/// son temps de jeu est compté.
pub fn create_shortcut(st: &AppState, key: &str) -> Res<PathBuf> {
    let g = st.game(key).ok_or("Jeu introuvable")?;
    let target = std::env::current_exe().map_err(|e| e.to_string())?;
    let name: String = g
        .name
        .chars()
        .filter(|c| !"<>:\"/\\|?*".contains(*c) && !c.is_control())
        .collect::<String>()
        .trim()
        .to_string();
    let name = if name.is_empty() {
        "Jeu".to_string()
    } else {
        name
    };
    let file = desktop()
        .ok_or("Bureau introuvable")?
        .join(format!("{name}.lnk"));
    let icon = g
        .exe
        .filter(|e| e.is_file() && has_ext(e, &["exe"]))
        .unwrap_or_else(|| target.clone());
    let mut link =
        mslnk::ShellLink::new(&target).map_err(|e| format!("Raccourci impossible : {e}"))?;
    link.set_arguments(Some(format!("--play={key}")));
    link.set_icon_location(Some(icon.to_string_lossy().to_string()));
    link.set_working_dir(target.parent().map(|d| d.to_string_lossy().to_string()));
    link.set_name(Some(format!("Lancer {} avec CLRE-Launcher", g.name)));
    link.create_lnk(&file)
        .map_err(|e| format!("Windows a refusé la création du raccourci : {e}"))?;
    Ok(file)
}

/// Clé du jeu demandé par un raccourci (`--play=<clé>`), si elle a une forme valide.
pub fn play_arg(args: &[String]) -> Option<String> {
    args.iter()
        .find_map(|a| a.strip_prefix("--play="))
        .filter(|k| {
            !k.is_empty()
                && k.len() < 200
                && k.chars()
                    .all(|c| c.is_ascii_alphanumeric() || ":-_.".contains(c))
        })
        .map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valide_les_options_de_lancement() {
        let o = clean_opts(
            &json!({ "args": "-windowed", "open": ["relatif.exe", "C:\\nexiste\\pas.exe"], "close": ["chrome.exe", "a&b.exe", "C:\\x.exe", "notepad"] }),
        );
        assert_eq!(o["args"], "-windowed");
        assert_eq!(o["open"], json!([]));
        assert_eq!(o["close"], json!(["chrome.exe"]));
    }

    #[test]
    fn cree_un_raccourci_windows() {
        let file = std::env::temp_dir().join(format!("clre-{}.lnk", std::process::id()));
        let target = std::env::current_exe().unwrap();
        let mut link = mslnk::ShellLink::new(&target).unwrap();
        link.set_arguments(Some("--play=123".into()));
        link.create_lnk(&file).unwrap();
        let bytes = std::fs::read(&file).unwrap();
        let _ = std::fs::remove_file(&file);
        assert_eq!(bytes[0], 0x4C); // en-tête des fichiers .lnk
        let arg: Vec<u8> = "--play=123"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert!(bytes.windows(arg.len()).any(|w| w == arg.as_slice()));
    }

    #[test]
    fn lit_la_cle_du_raccourci() {
        assert_eq!(
            play_arg(&["x".into(), "--play=epic:Fortnite".into()]),
            Some("epic:Fortnite".into())
        );
        assert_eq!(play_arg(&["--play=a b".into()]), None);
        assert_eq!(play_arg(&["--hidden".into()]), None);
    }
}
